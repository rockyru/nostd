<script setup lang="ts">
import { computed, nextTick, ref, watch } from 'vue';
import type { EditorTab } from '../stores/workspace';
import { renderMarkdownHtml } from '../utils/markdown';
import { renderMermaidIn } from '../utils/mermaid';
import { handleCodeCopyClick } from '../utils/codeCopy';
import { handleExternalLinkClick } from '../utils/externalLinks';

function onMarkdownClick(ev: MouseEvent): void {
  if (handleCodeCopyClick(ev)) return;
  handleExternalLinkClick(ev);
}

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

const previewKind = computed<'markdown' | 'json' | 'csv' | 'svg' | 'unsupported'>(() => {
  if (['md', 'markdown', 'mdx'].includes(fileExt.value)) return 'markdown';
  if (['json', 'jsonc'].includes(fileExt.value)) return 'json';
  if (['csv', 'tsv'].includes(fileExt.value)) return 'csv';
  if (fileExt.value === 'svg') return 'svg';
  return 'unsupported';
});

const markdownHtml = computed(() => {
  if (previewKind.value !== 'markdown') return '';
  return renderMarkdownHtml(props.tab.content);
});

const svgDataUrl = computed(() =>
  previewKind.value === 'svg'
    ? `data:image/svg+xml;charset=utf-8,${encodeURIComponent(props.tab.content)}`
    : '',
);

// Diagrams in Markdown previews (```mermaid blocks).
const mdBodyRef = ref<HTMLElement | null>(null);
watch(
  markdownHtml,
  async () => {
    await nextTick();
    void renderMermaidIn(mdBodyRef.value);
  },
  { immediate: true },
);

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
    <div
      v-if="previewKind === 'markdown'"
      ref="mdBodyRef"
      class="md-body"
      @click="onMarkdownClick"
      v-html="markdownHtml"
    />

    <div v-else-if="previewKind === 'svg'" class="svg-body">
      <!-- An <img> never runs scripts or loads resources from the SVG. -->
      <img class="svg-image" :src="svgDataUrl" :alt="tab.name" />
    </div>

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
      Preview is available for Markdown (.md), JSON (.json), CSV/TSV (.csv/.tsv) and SVG (.svg)
      files.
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

.md-body :deep(.code-block) {
  margin: 10px 0;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
  background: var(--bg-surface);
  overflow: hidden;
}

.md-body :deep(.code-block pre) {
  margin: 0;
  border: none;
  border-radius: 0;
}

.md-body :deep(.code-block-head) {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 4px 12px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border-subtle);
  font-family: var(--font-mono);
  font-size: 10px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.md-body :deep(.code-copy-btn) {
  display: inline-flex;
  align-items: center;
  gap: 4px;
  height: 20px;
  margin-right: -6px;
  padding: 0 6px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-muted);
  font-family: var(--font-sans);
  font-size: 10.5px;
  text-transform: none;
  letter-spacing: 0;
  cursor: pointer;
}

.md-body :deep(.code-copy-btn:hover) {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.md-body :deep(.code-copy-btn.copied) {
  color: var(--accent);
}

.md-body :deep(.code-copy-btn.failed) {
  color: var(--warn);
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
  border: 1px solid var(--danger-surface-border);
  border-radius: 6px;
  background: var(--danger-surface);
  color: var(--on-danger-surface);
  font-size: 12px;
}

.csv-scroll {
  overflow: auto;
  border: 1px solid var(--border-subtle);
  border-radius: 8px;
}

.svg-body {
  display: flex;
  justify-content: center;
  padding: 12px 0;
}

.svg-image {
  max-width: 100%;
  height: auto;
  background: repeating-conic-gradient(var(--bg-elevated) 0% 25%, transparent 0% 50%) 50% / 16px 16px;
}

.md-body :deep(.mermaid-diagram) {
  display: flex;
  justify-content: center;
  padding: 12px;
  overflow-x: auto;
}

.md-body :deep(.mermaid-diagram svg) {
  max-width: 100%;
  height: auto;
}

.md-body :deep(.mermaid-rendered:not(.mermaid-show-source) pre),
.md-body :deep(.mermaid-show-source .mermaid-diagram) {
  display: none;
}

.md-body :deep(.mermaid-toggle) {
  margin-left: auto;
  margin-right: 6px;
  padding: 1px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 11px;
  cursor: pointer;
}

.md-body :deep(.mermaid-error) {
  padding: 6px 10px;
  color: var(--status-failed, #e5484d);
  font-size: 12px;
}

.empty-preview {
  color: var(--text-muted);
  font-size: 12px;
}
</style>
