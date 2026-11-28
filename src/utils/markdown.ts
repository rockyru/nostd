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

const COPY_ICON_SVG =
  '<svg class="code-copy-icon" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true"><rect x="5" y="5" width="8.5" height="8.5" rx="1.75" fill="none" stroke="currentColor" stroke-width="1.4"/><path d="M10.5 3.25A1.75 1.75 0 0 0 8.75 1.5h-5A1.75 1.75 0 0 0 2 3.25v5c0 .97.78 1.75 1.75 1.75" fill="none" stroke="currentColor" stroke-width="1.4"/></svg>';

/** Copy-to-clipboard button rendered in every fenced code block header (handled by `handleCodeCopyClick`). */
export const CODE_COPY_BUTTON = `<button type="button" class="code-copy-btn" data-code-copy title="Copy code" aria-label="Copy code">${COPY_ICON_SVG}<span class="code-copy-label">Copy</span></button>`;

function normalizeWorkspaceRoot(workspaceRoot?: string | null): string | null {
  if (!workspaceRoot) return null;
  const cleaned = workspaceRoot.replace(/\\/g, '/').replace(/\/+$/, '');
  return cleaned.length > 0 ? cleaned : null;
}

/**
 * The home directory implied by a workspace root under `/Users/<name>` or
 * `/home/<name>`, so `~/…` paths written by agents can be matched. Null when
 * the root is not under a home directory.
 */
function homeFromRoot(root: string | null): string | null {
  const m = root?.match(/^(\/Users\/[^/]+|\/home\/[^/]+)(?=\/|$)/);
  return m ? m[1] : null;
}

/** Expands a leading `~/` with the home directory implied by the workspace root. */
function expandTilde(path: string, root: string | null): string {
  const home = homeFromRoot(root);
  return home && path.startsWith('~/') ? `${home}${path.slice(1)}` : path;
}

function toRelativeFileTarget(rawPath: string, workspaceRoot?: string | null): string {
  const cleaned = rawPath.replace(/\\/g, '/');
  const root = normalizeWorkspaceRoot(workspaceRoot);
  if (root && cleaned.startsWith(`${root}/`)) {
    return cleaned.slice(root.length + 1);
  }
  return cleaned;
}

function fileBaseName(rawPath: string): string {
  const normalized = rawPath.replace(/\\/g, '/').replace(/\/+$/, '');
  const idx = normalized.lastIndexOf('/');
  return idx === -1 ? normalized : normalized.slice(idx + 1) || normalized;
}

function renderFileChip(
  rawPath: string,
  workspaceRoot: string | null | undefined,
  explicitLabel?: string,
  lineNumber?: number | null,
): string {
  const relPath = toRelativeFileTarget(rawPath, workspaceRoot);
  const base = fileBaseName(relPath);
  const trimmedLabel = explicitLabel?.trim() ?? '';
  const looksLikeFullPath =
    trimmedLabel.startsWith('/') ||
    trimmedLabel.startsWith('file://') ||
    trimmedLabel.includes('/');
  const visible =
    trimmedLabel && !looksLikeFullPath
      ? trimmedLabel
      : lineNumber && lineNumber > 0
        ? `${base}:${lineNumber}`
        : base;
  const title = lineNumber && lineNumber > 0 ? `${relPath}:${lineNumber}` : relPath;
  const lineAttr = lineNumber && lineNumber > 0 ? ` data-file-line="${lineNumber}"` : '';
  return `<button type="button" class="md-file-link" data-file-path="${escapeHtml(relPath)}"${lineAttr} title="${escapeHtml(title)}">${escapeHtml(visible)}</button>`;
}

function parseFileUri(uri: string): { path: string; line: number | null } | null {
  if (!uri.startsWith('file://')) return null;
  let rest = uri.slice('file://'.length);
  let line: number | null = null;
  const hashIdx = rest.indexOf('#');
  if (hashIdx !== -1) {
    const frag = rest.slice(hashIdx + 1);
    rest = rest.slice(0, hashIdx);
    const lineMatch = frag.match(/^L(\d+)/i);
    if (lineMatch) line = Number(lineMatch[1]);
  }
  const colonLine = rest.match(/:(\d+)(?::\d+)?$/);
  if (colonLine) {
    line = line ?? Number(colonLine[1]);
    rest = rest.slice(0, colonLine.index);
  }
  try {
    rest = decodeURIComponent(rest);
  } catch {
    // keep raw path if malformed URI encoding
  }
  return rest ? { path: rest, line } : null;
}

const BARE_URL_RE = /\bhttps?:\/\/[^\s<>"'`]+/g;

/**
 * Drops sentence punctuation that follows a bare URL ("see https://x.dev.")
 * and a closing paren with no matching open paren in the URL ("(https://x.dev)").
 */
function trimUrlTrailing(url: string): string {
  let out = url;
  for (;;) {
    const last = out.charAt(out.length - 1);
    if (/[.,;:!?*_]/.test(last)) {
      out = out.slice(0, -1);
    } else if (last === ')' && (out.match(/\(/g)?.length ?? 0) < (out.match(/\)/g)?.length ?? 0)) {
      out = out.slice(0, -1);
    } else {
      return out;
    }
  }
}

/** Anchor for an http(s) link; clicks are routed to the system browser by the host view. */
function renderExternalLink(url: string, label: string): string {
  return `<a class="md-ext-link" href="${escapeHtml(url)}" title="${escapeHtml(url)}" target="_blank" rel="noopener noreferrer">${escapeHtml(label)}</a>`;
}

function escapeRegExp(raw: string): string {
  return raw.replace(/[.*+?^${}()|[\]\\]/g, '\\$&');
}

export function renderInlineMarkdown(text: string, workspaceRoot?: string | null): string {
  const placeholders: string[] = [];
  const hold = (html: string): string => {
    const idx = placeholders.push(html) - 1;
    return `@@NOSTD_MD_${idx}@@`;
  };

  // 1. Markdown file:// links -> clickable filename chip
  let staged = text.replace(/\[([^\]]+)\]\((file:\/\/[^)\s]+)\)/g, (_m, label: string, uri: string) => {
    const parsed = parseFileUri(uri);
    if (!parsed) return _m;
    return hold(renderFileChip(parsed.path, workspaceRoot, label, parsed.line));
  });

  // 2. Markdown http(s) links -> anchor
  staged = staged.replace(
    /\[([^\]]+)\]\((https?:\/\/[^)\s]+)\)/g,
    (_m, label: string, url: string) =>
      hold(renderExternalLink(url, label)),
  );

  const root = normalizeWorkspaceRoot(workspaceRoot);
  const absPathRe = root
    ? new RegExp(`${escapeRegExp(root)}/([^\\s\`'"()<>\\[\\]{},;]+)`, 'g')
    : null;

  // 3. Inline code spans (turn workspace-rooted absolute paths into clickable filename chips)
  staged = staged.replace(/`([^`]+)`/g, (_m, rawCode: string) => {
    const code = expandTilde(rawCode, root);
    if (root && code.startsWith(`${root}/`) && !/\s/.test(code)) {
      const m = code.match(/^(.+?)(?::(\d+)(?::\d+)?)?$/);
      if (m) {
        return hold(renderFileChip(m[1], root, undefined, m[2] ? Number(m[2]) : null));
      }
    }
    return hold(`<code>${escapeHtml(rawCode)}</code>`);
  });

  // 4. Bare http(s) URLs in plain prose -> anchor (code spans are already held)
  staged = staged.replace(BARE_URL_RE, (full: string) => {
    const url = trimUrlTrailing(full);
    return `${hold(renderExternalLink(url, url))}${full.slice(url.length)}`;
  });

  // 5. Bare workspace absolute (or `~/`) paths in plain prose
  const home = homeFromRoot(root);
  const tildePathRe =
    root && home
      ? new RegExp(`~${escapeRegExp(root.slice(home.length))}/([^\\s\`'"()<>\\[\\]{},;]+)`, 'g')
      : null;
  if (tildePathRe && root) {
    staged = staged.replace(tildePathRe, (full: string) => {
      const cleaned = full.replace(/[.)]+$/, '');
      const trailing = full.slice(cleaned.length);
      const m = expandTilde(cleaned, root).match(/^(.+?)(?::(\d+)(?::\d+)?)?$/);
      if (!m) return full;
      return `${hold(renderFileChip(m[1], root, undefined, m[2] ? Number(m[2]) : null))}${trailing}`;
    });
  }
  if (absPathRe && root) {
    staged = staged.replace(absPathRe, (full: string) => {
      const cleaned = full.replace(/[.)]+$/, '');
      const trailing = full.slice(cleaned.length);
      const m = cleaned.match(/^(.+?)(?::(\d+)(?::\d+)?)?$/);
      if (!m) return full;
      return `${hold(renderFileChip(m[1], root, undefined, m[2] ? Number(m[2]) : null))}${trailing}`;
    });
  }

  let out = escapeHtml(staged);
  out = out.replace(/\*\*([^*]+)\*\*/g, '<strong>$1</strong>');
  out = out.replace(/\*([^*]+)\*/g, '<em>$1</em>');
  out = out.replace(/@@NOSTD_MD_(\d+)@@/g, (_m, idxStr: string) => placeholders[Number(idxStr)] ?? '');
  return out;
}

/**
 * Renders an XSS-escaped Markdown subset (headings, ordered/unordered lists,
 * syntax-highlighted fenced code blocks, blockquotes, horizontal rules, tables,
 * clickable workspace file chips, and inline formatting) for both FilePreview
 * and AI chat responses.
 */
export function renderMarkdownHtml(source: string, workspaceRoot?: string | null): string {
  const lines = source.split(/\r?\n/);
  const html: string[] = [];
  let inCode = false;
  let codeLang = '';
  let codeHead = '';
  let codeLines: string[] = [];
  const closeCode = () => {
    html.push(`${codeHead}${codeLines.join('\n')}</code></pre></div>`);
    codeLines = [];
    codeHead = '';
  };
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
        // Mermaid blocks keep their (escaped) source as a fallback; renderMermaidIn
        // turns them into diagrams once mounted.
        const blockClass = codeLang === 'mermaid' ? 'code-block mermaid-block' : 'code-block';
        codeHead = `<div class="${blockClass}"><div class="code-block-head"><span>${label}</span>${CODE_COPY_BUTTON}</div><pre><code>`;
        codeLines = [];
      } else {
        inCode = false;
        codeLang = '';
        closeCode();
      }
      continue;
    }
    if (inCode) {
      codeLines.push(codeLang === 'mermaid' ? escapeHtml(line) : highlightCodeLine(line, codeLang));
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
      html.push(`<h${level}>${renderInlineMarkdown(heading[2], workspaceRoot)}</h${level}>`);
      continue;
    }

    if (trimmed.startsWith('> ')) {
      closeList();
      closeTable();
      html.push(`<blockquote>${renderInlineMarkdown(trimmed.slice(2), workspaceRoot)}</blockquote>`);
      continue;
    }

    if (/^[-*+]\s+/.test(trimmed)) {
      closeTable();
      if (listTag !== 'ul') {
        closeList();
        html.push('<ul>');
        listTag = 'ul';
      }
      html.push(`<li>${renderInlineMarkdown(trimmed.replace(/^[-*+]\s+/, ''), workspaceRoot)}</li>`);
      continue;
    }

    if (/^\d+\.\s+/.test(trimmed)) {
      closeTable();
      if (listTag !== 'ol') {
        closeList();
        html.push('<ol>');
        listTag = 'ol';
      }
      html.push(`<li>${renderInlineMarkdown(trimmed.replace(/^\d+\.\s+/, ''), workspaceRoot)}</li>`);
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
          html.push(`<th>${renderInlineMarkdown(c, workspaceRoot)}</th>`);
        }
        html.push('</tr></thead><tbody>');
      } else {
        html.push('<tr>');
        for (const c of cells) {
          html.push(`<td>${renderInlineMarkdown(c, workspaceRoot)}</td>`);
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
      const label = renderInlineMarkdown(pctColon[1].trim(), workspaceRoot);
      const sub = pctColon[3]
        ? `<div class="md-metric-sub">${renderInlineMarkdown(pctColon[3].trim(), workspaceRoot)}</div>`
        : '';
      html.push(
        `<div class="md-metric"><div class="md-metric-top"><span class="md-metric-label">${label}</span><span class="md-metric-pct">${pct}%</span></div><div class="md-metric-bar"><span style="width:${pct}%"></span></div>${sub}</div>`,
      );
      continue;
    }

    const pctLead = trimmed.match(/^(\d{1,3})%\s+(.+)$/);
    if (pctLead) {
      const pct = Math.min(100, Number(pctLead[1]));
      const parts = pctLead[2].split(/\s*[·•]\s*/);
      const label = renderInlineMarkdown(parts[0] ?? pctLead[2], workspaceRoot);
      const sub =
        parts.length > 1
          ? `<div class="md-metric-sub">${renderInlineMarkdown(parts.slice(1).join(' · '), workspaceRoot)}</div>`
          : '';
      html.push(
        `<div class="md-metric"><div class="md-metric-top"><span class="md-metric-label">${label}</span><span class="md-metric-pct">${pct}%</span></div><div class="md-metric-bar"><span style="width:${pct}%"></span></div>${sub}</div>`,
      );
      continue;
    }

    if (/^(Last \d+[hd]\s*[·•]|What's contributing)/i.test(trimmed)) {
      html.push(`<h4 class="md-subhead">${renderInlineMarkdown(trimmed, workspaceRoot)}</h4>`);
      continue;
    }

    const kvLine = trimmed.match(/^(Top [a-zA-Z ]{2,24}):\s+(.+)$/);
    if (kvLine) {
      html.push(
        `<div class="md-kv"><span class="md-kv-key">${renderInlineMarkdown(kvLine[1], workspaceRoot)}</span><span class="md-kv-val">${renderInlineMarkdown(kvLine[2], workspaceRoot)}</span></div>`,
      );
      continue;
    }

    html.push(`<p>${renderInlineMarkdown(trimmed, workspaceRoot)}</p>`);
  }

  closeList();
  closeTable();
  if (inCode) closeCode();
  return html.join('\n');
}
