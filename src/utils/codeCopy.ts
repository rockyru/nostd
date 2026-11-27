const COPIED_RESET_MS = 1500;

/**
 * Delegated click handler for the copy buttons that `renderMarkdownHtml`
 * puts in fenced code block headers. Returns true when the click was a copy
 * click (so callers can skip their own handling).
 */
export function handleCodeCopyClick(ev: MouseEvent): boolean {
  const btn = (ev.target as HTMLElement | null)?.closest<HTMLButtonElement>(
    'button[data-code-copy]',
  );
  if (!btn) return false;
  ev.preventDefault();
  ev.stopPropagation();
  const code = btn.closest('.code-block')?.querySelector('pre code');
  const text = (code?.textContent ?? '').replace(/\n$/, '');
  const label = btn.querySelector('.code-copy-label');
  const setState = (state: 'copied' | 'failed' | null) => {
    btn.classList.toggle('copied', state === 'copied');
    btn.classList.toggle('failed', state === 'failed');
    if (label) label.textContent = state === 'copied' ? 'Copied' : state === 'failed' ? 'Failed' : 'Copy';
  };
  const write = navigator.clipboard?.writeText(text) ?? Promise.reject(new Error('no clipboard'));
  void write
    .then(() => setState('copied'))
    .catch(() => setState('failed'))
    .finally(() => {
      window.setTimeout(() => {
        if (btn.isConnected) setState(null);
      }, COPIED_RESET_MS);
    });
  return true;
}
