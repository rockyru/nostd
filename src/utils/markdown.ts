function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

const CODE_KEYWORDS = new Set([
  'const',
  'let',
  'var',
  'function',
  'return',
  'if',
  'else',
  'for',
  'while',
  'switch',
  'case',
  'break',
  'continue',
  'import',
  'export',
  'from',
  'default',
  'type',
  'interface',
  'class',
  'extends',
  'implements',
  'async',
  'await',
  'try',
  'catch',
  'throw',
  'new',
  'true',
  'false',
  'null',
  'undefined',
  'fn',
  'pub',
  'struct',
  'enum',
  'impl',
  'trait',
  'use',
  'mod',
  'match',
  'mut',
  'ref',
  'self',
  'Self',
  'def',
  'None',
  'True',
  'False',
  'SELECT',
  'FROM',
  'WHERE',
]);

const TOKEN_RE =
  /(\/\/.*$|#.*$|"(?:\\.|[^"\\])*"|'(?:\\.|[^'\\])*'|`(?:\\.|[^`\\])*`|\b\d+(?:\.\d+)?\b|\b[A-Za-z_][A-Za-z0-9_]*\b)/;

function highlightCodeLine(rawLine: string, lang: string): string {
  const out: string[] = [];
  let rest = rawLine;
  while (rest.length > 0) {
    const match = TOKEN_RE.exec(rest);
    if (!match) {
      out.push(escapeHtml(rest));
      break;
    }
    if (match.index > 0) {
      out.push(escapeHtml(rest.slice(0, match.index)));
    }
    const tok = match[0];
    const escaped = escapeHtml(tok);
    if (
      tok.startsWith('//') ||
      (tok.startsWith('#') &&
        ['py', 'python', 'sh', 'bash', 'zsh', 'yaml', 'yml', 'toml', ''].includes(lang))
    ) {
      out.push(`<span class="tok-com">${escaped}</span>`);
    } else if (tok.startsWith('"') || tok.startsWith("'") || tok.startsWith('`')) {
      out.push(`<span class="tok-str">${escaped}</span>`);
    } else if (/^\d/.test(tok)) {
      out.push(`<span class="tok-num">${escaped}</span>`);
    } else if (CODE_KEYWORDS.has(tok)) {
      out.push(`<span class="tok-kw">${escaped}</span>`);
    } else if (/^[A-Z][A-Za-z0-9_]*$/.test(tok)) {
      out.push(`<span class="tok-type">${escaped}</span>`);
    } else {
      out.push(escaped);
    }
    rest = rest.slice(match.index + tok.length);
  }
  return out.join('');
}

export function renderInlineMarkdown(text: string): string {
  let out = escapeHtml(text);
  out = out.replace(/`([^`]+)`/g, '<code>$1</code>');
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/\*([^*]+)\*/g, '<em>$1</em>');
  out = out.replace(
    /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g,
    '<a href="$2" target="_blank" rel="noopener noreferrer">$1</a>',
  );
  return out;
}

/**
 * Renders an XSS-escaped Markdown subset (headings, ordered/unordered lists,
 * syntax-highlighted fenced code blocks, blockquotes, horizontal rules, tables,
 * and inline formatting) for both FilePreview and AI chat responses.
 */
export function renderMarkdownHtml(source: string): string {
  const lines = source.split(/\r?\n/);
  const html: string[] = [];
  let inCode = false;
  let codeLang = '';
  let listTag: 'ul' | 'ol' | null = null;
  let inTable = false;

  const closeList = () => {
    if (listTag) {
      html.push(`</${listTag}>`);
      listTag = null;
    }
  };
  const closeTable = () => {
    if (inTable) {
      html.push('</tbody></table></div>');
      inTable = false;
    }
  };

  for (let i = 0; i < lines.length; i += 1) {
    const line = lines[i];
    if (line.trim().startsWith('```')) {
      closeList();
      closeTable();
      if (!inCode) {
        inCode = true;
        codeLang = line.trim().slice(3).trim().toLowerCase();
        const label = escapeHtml(codeLang || 'code');
        html.push(
          `<div class="code-block"><div class="code-block-head"><span>${label}</span></div><pre><code>`,
        );
      } else {
        inCode = false;
        codeLang = '';
        html.push('</code></pre></div>');
      }
      continue;
    }
    if (inCode) {
      html.push(`${highlightCodeLine(line, codeLang)}\n`);
      continue;
    }

    const trimmed = line.trim();
    if (!trimmed) {
      closeList();
      closeTable();
      continue;
    }

    if (/^---+$/.test(trimmed)) {
      closeList();
      closeTable();
      html.push('<hr />');
      continue;
    }

    const heading = trimmed.match(/^(#{1,6})\s+(.+)$/);
    if (heading) {
      closeList();
      closeTable();
      const level = heading[1].length;
      html.push(`<h${level}>${renderInlineMarkdown(heading[2])}</h${level}>`);
      continue;
    }

    if (trimmed.startsWith('> ')) {
      closeList();
      closeTable();
      html.push(`<blockquote>${renderInlineMarkdown(trimmed.slice(2))}</blockquote>`);
      continue;
    }

    if (/^[-*+]\s+/.test(trimmed)) {
      closeTable();
      if (listTag !== 'ul') {
        closeList();
        html.push('<ul>');
        listTag = 'ul';
      }
      html.push(`<li>${renderInlineMarkdown(trimmed.replace(/^[-*+]\s+/, ''))}</li>`);
      continue;
    }

    if (/^\d+\.\s+/.test(trimmed)) {
      closeTable();
      if (listTag !== 'ol') {
        closeList();
        html.push('<ol>');
        listTag = 'ol';
      }
      html.push(`<li>${renderInlineMarkdown(trimmed.replace(/^\d+\.\s+/, ''))}</li>`);
      continue;
    }

    if (trimmed.startsWith('|') && trimmed.endsWith('|')) {
      closeList();
      const cells = trimmed
        .slice(1, -1)
        .split('|')
        .map((c) => c.trim());
      if (cells.every((c) => /^:?-{2,}:?$/.test(c))) {
        continue;
      }
      if (!inTable) {
        inTable = true;
        html.push('<div class="table-scroll"><table><thead><tr>');
        for (const c of cells) {
          html.push(`<th>${renderInlineMarkdown(c)}</th>`);
        }
        html.push('</tr></thead><tbody>');
      } else {
        html.push('<tr>');
        for (const c of cells) {
          html.push(`<td>${renderInlineMarkdown(c)}</td>`);
        }
        html.push('</tr>');
      }
      continue;
    }

    closeList();
    closeTable();

    const pctColon = trimmed.match(/^([^:]{2,42}):\s+(\d{1,3})%\s+used(?:\s*[·•-]\s*(.+))?$/i);
    if (pctColon) {
      const pct = Math.min(100, Number(pctColon[2]));
      const label = renderInlineMarkdown(pctColon[1].trim());
      const sub = pctColon[3] ? `<div class="md-metric-sub">${renderInlineMarkdown(pctColon[3].trim())}</div>` : '';
      html.push(
        `<div class="md-metric"><div class="md-metric-top"><span class="md-metric-label">${label}</span><span class="md-metric-pct">${pct}%</span></div><div class="md-metric-bar"><span style="width:${pct}%"></span></div>${sub}</div>`,
      );
      continue;
    }

    const pctLead = trimmed.match(/^(\d{1,3})%\s+(.+)$/);
    if (pctLead) {
      const pct = Math.min(100, Number(pctLead[1]));
      const parts = pctLead[2].split(/\s*[·•]\s*/);
      const label = renderInlineMarkdown(parts[0] ?? pctLead[2]);
      const sub = parts.length > 1 ? `<div class="md-metric-sub">${renderInlineMarkdown(parts.slice(1).join(' · '))}</div>` : '';
      html.push(
        `<div class="md-metric"><div class="md-metric-top"><span class="md-metric-label">${label}</span><span class="md-metric-pct">${pct}%</span></div><div class="md-metric-bar"><span style="width:${pct}%"></span></div>${sub}</div>`,
      );
      continue;
    }

    if (/^(Last \d+[hd]\s*[·•]|What's contributing)/i.test(trimmed)) {
      html.push(`<h4 class="md-subhead">${renderInlineMarkdown(trimmed)}</h4>`);
      continue;
    }

    const kvLine = trimmed.match(/^(Top [a-zA-Z ]{2,24}):\s+(.+)$/);
    if (kvLine) {
      html.push(
        `<div class="md-kv"><span class="md-kv-key">${renderInlineMarkdown(kvLine[1])}</span><span class="md-kv-val">${renderInlineMarkdown(kvLine[2])}</span></div>`,
      );
      continue;
    }

    html.push(`<p>${renderInlineMarkdown(trimmed)}</p>`);
  }

  closeList();
  closeTable();
  if (inCode) html.push('</code></pre></div>');
  return html.join('\n');
}
