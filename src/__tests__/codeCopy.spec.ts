import { afterEach, describe, expect, it, vi } from 'vitest';
import { renderMarkdownHtml } from '../utils/markdown';
import { handleCodeCopyClick } from '../utils/codeCopy';

describe('code block copy button', () => {
  afterEach(() => {
    vi.restoreAllMocks();
    document.body.innerHTML = '';
  });

  it('renders a copy button in every fenced code block header', () => {
    const html = renderMarkdownHtml('```ts\nconst a = 1;\n```\n\n```\nls\n```');
    expect(html.match(/data-code-copy/g)).toHaveLength(2);
  });

  it('copies the raw code text (not highlight markup) to the clipboard', async () => {
    const writeText = vi.fn().mockResolvedValue(undefined);
    Object.defineProperty(navigator, 'clipboard', { value: { writeText }, configurable: true });
    document.body.innerHTML = renderMarkdownHtml('```ts\nconst a = "x <b>";\nreturn a;\n```');
    const btn = document.querySelector<HTMLButtonElement>('button[data-code-copy]')!;
    const ev = new MouseEvent('click', { bubbles: true });
    Object.defineProperty(ev, 'target', { value: btn.querySelector('svg') ?? btn });

    expect(handleCodeCopyClick(ev)).toBe(true);
    expect(writeText).toHaveBeenCalledWith('const a = "x <b>";\nreturn a;');
    await Promise.resolve();
    await Promise.resolve();
    expect(btn.classList.contains('copied')).toBe(true);
    expect(btn.textContent).toContain('Copied');
  });

  it('ignores clicks outside copy buttons', () => {
    document.body.innerHTML = '<p>hi</p>';
    const ev = new MouseEvent('click');
    Object.defineProperty(ev, 'target', { value: document.querySelector('p') });
    expect(handleCodeCopyClick(ev)).toBe(false);
  });
});
