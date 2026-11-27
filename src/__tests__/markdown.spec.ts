import { describe, expect, it } from 'vitest';
import { renderInlineMarkdown, renderMarkdownHtml } from '../utils/markdown';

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
    expect(html).toContain('<a href="https://example.com"');
    expect(html).not.toContain('<script>');
  });
});
