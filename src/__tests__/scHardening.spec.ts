import { describe, expect, it } from 'vitest';
import { renderMarkdownHtml } from '../utils/markdown';
import { taskLinkChipLabel } from '../utils/taskLinks';
import { mcpServeCommand } from '../utils/contextIndex';

/** SC-17 adversarial pass over what the SC views render as HTML. */
describe('spec Markdown preview hardening', () => {
  function dom(html: string): HTMLElement {
    const el = document.createElement('div');
    el.innerHTML = html;
    return el;
  }

  it('escapes script, event-handler and iframe markup', () => {
    const el = dom(
      renderMarkdownHtml(
        [
          '# Spec <script>alert(1)</script>',
          '<img src=x onerror=alert(1)>',
          '<iframe src="https://evil.example"></iframe>',
          '- item <svg onload=alert(1)>',
          '| a | <b onclick=x>b</b> |',
          '|---|---|',
          '| <script>x</script> | y |',
        ].join('\n'),
      ),
    );
    expect(el.querySelector('script, img, iframe, svg, b[onclick]')).toBeNull();
    for (const node of el.querySelectorAll('*')) {
      for (const attr of node.getAttributeNames()) expect(attr.startsWith('on')).toBe(false);
    }
    expect(el.textContent).toContain('<script>alert(1)</script>');
  });

  it('never emits javascript:, data: or vbscript: links', () => {
    const el = dom(
      renderMarkdownHtml(
        [
          '[click](javascript:alert(1))',
          '[data](data:text/html;base64,PHNjcmlwdD4=)',
          '[vb](vbscript:msgbox)',
          '[ok](https://example.com/a)',
          '<a href="javascript:alert(1)">raw</a>',
        ].join('\n'),
      ),
    );
    const hrefs = [...el.querySelectorAll('a')].map((a) => a.getAttribute('href') ?? '');
    expect(hrefs).toEqual(['https://example.com/a']);
  });

  it('renders huge headings and lines quickly and escaped', () => {
    const huge = `# ${'A'.repeat(200_000)}<script>`;
    const t = performance.now();
    const html = renderMarkdownHtml(`${huge}\n${'x'.repeat(500_000)}`);
    expect(performance.now() - t).toBeLessThan(2_000);
    expect(dom(html).querySelector('script')).toBeNull();
  });
});

describe('new SC UI strings stay inert', () => {
  it('task chips and MCP command lines are plain text', () => {
    expect(taskLinkChipLabel({ taskKey: '<b>x</b>', specKey: null })).toBe('Task <b>x</b>');
    // Interpolated as text by Vue; a hostile id cannot escape shell quoting.
    expect(mcpServeCommand("a'; rm -rf ~; '", [{ repoId: '$(id)', enabled: true }])).toBe(
      `nostd-context serve --mcp --workspace 'a'\\''; rm -rf ~; '\\''' --repo '$(id)'`,
    );
  });
});
