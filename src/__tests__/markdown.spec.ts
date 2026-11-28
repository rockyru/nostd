import { describe, expect, it } from 'vitest';
import { renderInlineMarkdown, renderMarkdownHtml } from '../utils/markdown';
import { fileOpenKind, hasFilePreview } from '../utils/fileKind';

describe('mermaid code blocks', () => {
  it('marks ```mermaid blocks for diagram rendering and keeps their source escaped, unhighlighted', () => {
    const html = renderMarkdownHtml('```mermaid\ngraph TD\n  A["<b>x</b>"] --> B\n```');
    expect(html).toContain('class="code-block mermaid-block"');
    expect(html).toContain('A[&quot;&lt;b&gt;x&lt;/b&gt;&quot;] --&gt; B');
    expect(html).not.toContain('<b>x</b>');
    // Other languages are unchanged.
    expect(renderMarkdownHtml('```ts\nconst a = 1\n```')).not.toContain('mermaid-block');
  });
});

describe('file open kinds', () => {
  it('routes images, PDFs and HTML by extension, case-insensitively', () => {
    expect(fileOpenKind('docs/Arch.PNG')).toBe('image');
    expect(fileOpenKind('a.jpeg')).toBe('image');
    expect(fileOpenKind('report.pdf')).toBe('pdf');
    expect(fileOpenKind('site/index.HTM')).toBe('html');
    expect(fileOpenKind('diagram.svg')).toBe('text');
    expect(fileOpenKind('Makefile')).toBe('text');
    expect(fileOpenKind('.env')).toBe('text');
    expect(hasFilePreview('diagram.svg')).toBe(true);
    expect(hasFilePreview('notes.md')).toBe(true);
    expect(hasFilePreview('main.rs')).toBe(false);
  });
});

describe('markdown clickable file paths', () => {
  const root = '/Users/dev/nostd-dev';

  it('renders file:// links as clickable filename chips with relative paths and line numbers', () => {
    const html = renderInlineMarkdown(
      'Updated [AgentDashboard.vue](file:///Users/dev/nostd-dev/src/features/agents/AgentDashboard.vue#L42-L55)',
      root,
    );
    expect(html).toContain('class="md-file-link"');
    expect(html).toContain('data-file-path="src/features/agents/AgentDashboard.vue"');
    expect(html).toContain('data-file-line="42"');
    expect(html).toContain('>AgentDashboard.vue</button>');
  });

  it('makes ~/ paths inside the workspace clickable', () => {
    const codeHtml = renderInlineMarkdown(
      'I made the PDF: `~/nostd-dev/docs/Report_2026-11-29.pdf`. It has 3 pages.',
      root,
    );
    expect(codeHtml).toContain('data-file-path="docs/Report_2026-11-29.pdf"');
    expect(codeHtml).toContain('>Report_2026-11-29.pdf</button>');
    const proseHtml = renderInlineMarkdown('Open ~/nostd-dev/src/App.vue:12.', root);
    expect(proseHtml).toContain('data-file-path="src/App.vue"');
    expect(proseHtml).toContain('data-file-line="12"');
    expect(proseHtml).toContain('</button>.');
    // Outside the workspace, or with no home-based root: stays plain code.
    expect(renderInlineMarkdown('`~/other/file.pdf`', root)).toContain('<code>~/other/file.pdf</code>');
    expect(renderInlineMarkdown('`~/x/a.pdf`', '/opt/x')).toContain('<code>~/x/a.pdf</code>');
  });

  it('shortens absolute workspace paths in inline code and plain text to clickable filenames', () => {
    const codeHtml = renderInlineMarkdown(
      'See `/Users/dev/nostd-dev/src/App.vue:120` for details.',
      root,
    );
    expect(codeHtml).toContain('data-file-path="src/App.vue"');
    expect(codeHtml).toContain('data-file-line="120"');
    expect(codeHtml).toContain('>App.vue:120</button>');

    const proseHtml = renderMarkdownHtml(
      '- Fixed /Users/dev/nostd-dev/src/utils/turnSummary.ts cleanly.',
      root,
    );
    expect(proseHtml).toContain('data-file-path="src/utils/turnSummary.ts"');
    expect(proseHtml).toContain('>turnSummary.ts</button>');
  });

  it('preserves standard https links and escapes HTML safely', () => {
    const html = renderInlineMarkdown(
      'Check [docs](https://example.com) and `<script>alert(1)</script>`',
      root,
    );
    expect(html).toContain('<a class="md-ext-link" href="https://example.com"');
    expect(html).toContain('>docs</a>');
    expect(html).not.toContain('<script>');
  });
});

describe('bare links in chat', () => {
  const links = (html: string) => [...html.matchAll(/href="([^"]+)"/g)].map((m) => m[1]);

  it('turns bare http(s) URLs into links and leaves trailing punctuation outside', () => {
    const html = renderInlineMarkdown('Deployed to https://app.example.dev/x?a=1&b=2. Also (see http://localhost:5173)!');
    expect(links(html)).toEqual(['https://app.example.dev/x?a=1&amp;b=2', 'http://localhost:5173']);
    expect(html).toContain('</a>. Also (see ');
    expect(html).toContain('</a>)!');
  });

  it('keeps balanced parentheses that belong to the URL', () => {
    const html = renderInlineMarkdown('Read https://en.wikipedia.org/wiki/Rust_(programming_language) now');
    expect(links(html)).toEqual(['https://en.wikipedia.org/wiki/Rust_(programming_language)']);
  });

  it('does not link URLs inside code spans or double-link markdown links', () => {
    expect(renderInlineMarkdown('Run `curl https://example.com/api`')).not.toContain('<a ');
    const html = renderInlineMarkdown('[https://example.com](https://example.com)');
    expect(links(html)).toEqual(['https://example.com']);
  });

  it('does not link other schemes and escapes injected markup', () => {
    expect(renderInlineMarkdown('javascript:alert(1) and ftp://x.org')).not.toContain('<a ');
    const html = renderInlineMarkdown('https://x.dev/"><img src=x onerror=alert(1)>');
    expect(html).not.toContain('<img');
    expect(links(html)).toEqual(['https://x.dev/']);
  });

  it('links bare URLs in rendered chat paragraphs and lists', () => {
    const html = renderMarkdownHtml('Preview:\n\n- https://preview.example.dev\n');
    expect(links(html)).toEqual(['https://preview.example.dev']);
  });
});
