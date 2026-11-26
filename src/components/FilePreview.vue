<script setup lang="ts">
import { computed } from 'vue';
import type { EditorTab } from '../stores/workspace';

const props = defineProps<{
  tab: EditorTab;
}>();

defineEmits<{
  (e: 'open-source'): void;
}>();

const fileExt = computed(() => {
  const lower = props.tab.name.toLowerCase();
  const idx = lower.lastIndexOf('.');
  return idx >= 0 ? lower.slice(idx + 1) : '';
});

const previewKind = computed<'markdown' | 'json' | 'csv' | 'unsupported'>(() => {
  if (['md', 'markdown', 'mdx'].includes(fileExt.value)) return 'markdown';
  if (['json', 'jsonc'].includes(fileExt.value)) return 'json';
  if (['csv', 'tsv'].includes(fileExt.value)) return 'csv';
  return 'unsupported';
});

function escapeHtml(raw: string): string {
  return raw
    .replace(/&/g, '&amp;')
    .replace(/</g, '&lt;')
    .replace(/>/g, '&gt;')
    .replace(/"/g, '&quot;')
    .replace(/'/g, '&#39;');
}

function renderInlineMarkdown(text: string): string {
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

const markdownHtml = computed(() => {
  if (previewKind.value !== 'markdown') return '';
  const lines = props.tab.content.split(/\r?\n/);
  const html: string[] = [];
  let inCode = false;
  let inList = false;
  let inTable = false;

  const closeList = () => {
    if (inList) {
      html.push('</ul>');
      inList = false;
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
        html.push('<pre><code>');
      } else {
        inCode = false;
        html.push('</code></pre>');
      }
      continue;
    }
    if (inCode) {
      html.push(`${escapeHtml(line)}\n`);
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
      if (!inList) {
        html.push('<ul>');
        inList = true;
      }
      html.push(`<li>${renderInlineMarkdown(trimmed.replace(/^[-*+]\s+/, ''))}</li>`);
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
    html.push(`<p>${renderInlineMarkdown(trimmed)}</p>`);
  }

  closeList();
  closeTable();
  if (inCode) html.push('</code></pre>');
  return html.join('\n');
});

const jsonState = computed(() => {
  if (previewKind.value !== 'json') return null;
  try {
    const parsed = JSON.parse(props.tab.content) as unknown;
    const summary = Array.isArray(parsed)
      ? `Array (${parsed.length} items)`
      : parsed && typeof parsed === 'object'
        ? `Object (${Object.keys(parsed as Record<string, unknown>).length} keys)`
        : typeof parsed;
    return {
      ok: true as const,
      summary,
      formatted: JSON.stringify(parsed, null, 2),
    };
  } catch (err) {
    return {
      ok: false as const,
      error: err instanceof Error ? err.message : String(err),
    };
  }
});

function parseDelimitedRows(content: string, delimiter: string): string[][] {
  const rows: string[][] = [];
  let row: string[] = [];
  let cell = '';
  let inQuotes = false;

  for (let i = 0; i < content.length; i += 1) {
    const ch = content[i];
    const next = content[i + 1];
    if (inQuotes) {
      if (ch === '"' && next === '"') {
        cell += '"';
        i += 1;
      } else if (ch === '"') {
        inQuotes = false;
      } else {
        cell += ch;
      }
    } else if (ch === '"') {
      inQuotes = true;
    } else if (ch === delimiter) {
      row.push(cell);
      cell = '';
    } else if (ch === '\r' && next === '\n') {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = '';
      i += 1;
    } else if (ch === '\n' || ch === '\r') {
      row.push(cell);
      rows.push(row);
      row = [];
      cell = '';
    } else {
      cell += ch;
    }
  }
  if (cell.length > 0 || row.length > 0) {
    row.push(cell);
    rows.push(row);
  }
  return rows.filter((r) => r.some((c) => c.trim() !== ''));
}

const csvTable = computed(() => {
  if (previewKind.value !== 'csv') return null;
  const delim = fileExt.value === 'tsv' ? '\t' : ',';
  const rows = parseDelimitedRows(props.tab.content, delim);
  return {
    headers: rows[0] ?? [],
    body: rows.slice(1),
    totalRows: Math.max(0, rows.length - 1),
  };
});
</script>

<template>
  <div class="file-preview">
    <div class="preview-bar">
      <span class="preview-label">Preview · {{ tab.name }}</span>
      <button type="button" class="source-btn" @click="$emit('open-source')">
        Source
      </button>
    </div>
    <div v-if="previewKind === 'markdown'" class="md-body" v-html="markdownHtml" />

    <div v-else-if="previewKind === 'json' && jsonState" class="json-body">
      <div v-if="jsonState.ok" class="preview-meta">
        <span>Valid JSON</span>
        <span>{{ jsonState.summary }}</span>
      </div>
      <div v-else class="json-error">
        Invalid JSON: {{ jsonState.error }}
      </div>
      <pre v-if="jsonState.ok" class="json-pre">{{ jsonState.formatted }}</pre>
    </div>

    <div v-else-if="previewKind === 'csv' && csvTable" class="csv-body">
      <div class="preview-meta">
        <span>{{ fileExt.toUpperCase() }} Table</span>
        <span>{{ csvTable.totalRows }} rows × {{ csvTable.headers.length }} cols</span>
      </div>
      <div v-if="csvTable.headers.length === 0" class="empty-preview">Empty table</div>
      <div v-else class="csv-scroll">
        <table class="csv-table">
          <thead>
            <tr>
              <th v-for="(h, idx) in csvTable.headers" :key="idx">{{ h }}</th>
            </tr>
          </thead>
          <tbody>
            <tr v-for="(r, rIdx) in csvTable.body" :key="rIdx">
              <td v-for="(_h, cIdx) in csvTable.headers" :key="cIdx">{{ r[cIdx] ?? '' }}</td>
            </tr>
          </tbody>
        </table>
      </div>
    </div>

    <div v-else class="empty-preview">
      Preview is available for Markdown (.md), JSON (.json), and CSV/TSV (.csv/.tsv) files.
    </div>
  </div>
</template>

<style scoped>
.file-preview {
  height: 100%;
  width: 100%;
  box-sizing: border-box;
  overflow: auto;
  padding: 14px 28px 24px;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.preview-bar {
  display: flex;
  align-items: center;
  justify-content: space-between;
  margin-bottom: 14px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--border-subtle);
}

.preview-label {
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--text-muted);
}

.source-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 11px;
  padding: 3px 9px;
  cursor: pointer;
}

.md-body :deep(.table-scroll) {
  overflow-x: auto;
  max-width: 100%;
  margin: 10px 0;
}

.preview-meta {
  display: flex;
  justify-content: space-between;
  font-size: 11px;
  font-family: var(--font-mono);
  color: var(--text-muted);
  margin-bottom: 12px;
  padding-bottom: 8px;
  border-bottom: 1px solid var(--border-subtle);
}

.md-body {
  width: 100%;
  max-width: 1200px;
  margin: 0 auto;
  line-height: 1.6;
  font-size: 13px;
}

.md-body :deep(h1),
.md-body :deep(h2),
.md-body :deep(h3) {
  margin-top: 18px;
  margin-bottom: 8px;
  border-bottom: 1px solid var(--border-subtle);
  padding-bottom: 4px;
}

.md-body :deep(pre) {
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  padding: 12px;
  overflow-x: auto;
  font-family: var(--font-mono);
  font-size: 12px;
}

.md-body :deep(code) {
  font-family: var(--font-mono);
  background: var(--bg-surface);
  padding: 1px 4px;
  border-radius: 4px;
  font-size: 12px;
}

.md-body :deep(blockquote) {
  margin: 10px 0;
  padding: 4px 12px;
  border-left: 3px solid var(--accent);
  color: var(--text-secondary);
}

.md-body :deep(table),
.csv-table {
  width: 100%;
  border-collapse: collapse;
  font-size: 12px;
}

.md-body :deep(th),
.md-body :deep(td),
.csv-table th,
.csv-table td {
  border: 1px solid var(--border-subtle);
  padding: 6px 10px;
  text-align: left;
}

.md-body :deep(th),
.csv-table th {
  background: var(--bg-surface);
  font-weight: 600;
  position: sticky;
  top: 0;
}

.json-pre {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-word;
}

.json-error {
  padding: 10px 12px;
  border: 1px solid var(--danger);
  border-radius: 6px;
  color: var(--danger);
  font-size: 12px;
}

.csv-scroll {
  overflow: auto;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
}

.empty-preview {
  color: var(--text-muted);
  font-size: 12px;
}
</style>
