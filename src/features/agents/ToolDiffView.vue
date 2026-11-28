<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  collapseContext,
  diffLines,
  diffStats,
  findSnippetLine,
  toWorkspaceRelative,
  type ToolDiff,
} from '../../utils/toolDiff';
import { detectLanguage } from '../editor/monacoWorkers';
import { highlightLines, plainLines } from './codeHighlight';

/**
 * Claude Code style file-edit block: "Update(path)" header, line-numbered
 * rows with added lines in green / removed lines in red, syntax colored.
 */

const props = defineProps<{
  diff: ToolDiff;
  status?: string;
}>();

const emit = defineEmits<{
  (e: 'open', relativePath: string): void;
}>();

const workspace = useWorkspaceStore();
const agents = useAgentsStore();
const MAX_ROWS = 400;

/** The session's own folder (isolated worktree or repository), else the open folder. */
const sessionWorkdir = computed(() => agents.activeSession?.workdir ?? null);
const relativePath = computed(() =>
  toWorkspaceRelative(
    props.diff.path,
    sessionWorkdir.value || workspace.workspace?.canonicalPath,
  ),
);
const displayPath = computed(() => relativePath.value ?? props.diff.path);

const allRows = computed(() => collapseContext(diffLines(props.diff.oldText, props.diff.newText)));
const rows = computed(() => allRows.value.slice(0, MAX_ROWS));
const hiddenRows = computed(() => Math.max(0, allRows.value.length - MAX_ROWS));
const stats = computed(() => diffStats(allRows.value));

const verb = computed(() => (props.diff.isNewFile ? 'Write' : 'Update'));
const summary = computed(() => {
  if (props.diff.isNewFile) {
    return `Wrote ${stats.value.added} line${stats.value.added === 1 ? '' : 's'} to ${displayPath.value}`;
  }
  const a = stats.value.added;
  const r = stats.value.removed;
  return `Updated ${displayPath.value} with ${a} addition${a === 1 ? '' : 's'} and ${r} removal${r === 1 ? '' : 's'}`;
});

// --- line numbers: resolve where the snippet sits in the real file ---
const startLine = ref(1);

async function resolveStartLine(): Promise<void> {
  startLine.value = 1;
  const rel = relativePath.value;
  if (props.diff.isNewFile || !rel || !props.diff.newText) return;
  // After the edit is applied the new text is on disk; before, the old text is.
  const snippet = props.status === 'completed' ? props.diff.newText : props.diff.oldText;
  try {
    const file = await workspace.readSessionText(sessionWorkdir.value, rel);
    const line = findSnippetLine(file.content, snippet);
    if (line !== null) startLine.value = line;
  } catch {
    // File unreadable / outside sandbox: keep snippet-relative numbering.
  }
}

watch(
  () => [props.diff.path, props.diff.oldText, props.diff.newText, props.status] as const,
  () => void resolveStartLine(),
  { immediate: true },
);

function lineNo(oldIdx: number, newIdx: number): number | '' {
  if (newIdx >= 0) return startLine.value + newIdx;
  if (oldIdx >= 0) return startLine.value + oldIdx;
  return '';
}

// --- syntax highlighting ---
const oldHtml = ref<string[]>([]);
const newHtml = ref<string[]>([]);

async function highlight(): Promise<void> {
  const lang = detectLanguage(props.diff.path);
  const theme = workspace.settings.theme;
  const oldText = props.diff.oldText;
  const newText = props.diff.newText;
  oldHtml.value = plainLines(oldText);
  newHtml.value = plainLines(newText);
  const [o, n] = await Promise.all([
    highlightLines(oldText, lang, theme),
    highlightLines(newText, lang, theme),
  ]);
  // Ignore stale results if the diff changed meanwhile.
  if (oldText === props.diff.oldText && newText === props.diff.newText) {
    oldHtml.value = o;
    newHtml.value = n;
  }
}

watch(
  () => [props.diff.path, props.diff.oldText, props.diff.newText, workspace.settings.theme] as const,
  () => void highlight(),
  { immediate: true },
);

function rowHtml(type: string, oldIdx: number, newIdx: number): string {
  if (type === 'del') return oldHtml.value[oldIdx] ?? '';
  return newHtml.value[newIdx] ?? oldHtml.value[oldIdx] ?? '';
}
</script>

<template>
  <div class="tool-diff">
    <div class="td-head">
      <span class="td-dot" :class="status ?? 'pending'" />
      <span class="td-verb">{{ verb }}</span>(<button
        type="button"
        class="td-path"
        :disabled="!relativePath"
        :title="relativePath ? `Open ${relativePath}` : diff.path"
        @click="relativePath && emit('open', relativePath)"
      >{{ displayPath }}</button>)
      <span class="td-stat add">+{{ stats.added }}</span>
      <span v-if="!diff.isNewFile" class="td-stat del">−{{ stats.removed }}</span>
    </div>
    <div class="td-summary">⎿ {{ summary }}</div>
    <div class="td-body">
      <div
        v-for="(row, idx) in rows"
        :key="idx"
        class="td-row"
        :class="row.type"
      >
        <template v-if="row.type === 'gap'">
          <span class="td-num" />
          <span class="td-sign" />
          <span class="td-code td-gap">⋯ {{ row.text }}</span>
        </template>
        <template v-else>
          <span class="td-num">{{ lineNo(row.oldIdx, row.newIdx) }}</span>
          <span class="td-sign">{{ row.type === 'add' ? '+' : row.type === 'del' ? '-' : ' ' }}</span>
          <!-- Monaco colorizer output: HTML-escaped token spans. -->
          <span class="td-code" v-html="rowHtml(row.type, row.oldIdx, row.newIdx)" />
        </template>
      </div>
      <div v-if="hiddenRows > 0" class="td-row gap">
        <span class="td-num" />
        <span class="td-sign" />
        <span class="td-code td-gap">… {{ hiddenRows }} more lines</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.tool-diff {
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.5;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.td-head {
  display: flex;
  align-items: center;
  gap: 0;
  color: var(--text-primary);
  min-width: 0;
}

.td-dot {
  width: 7px;
  height: 7px;
  border-radius: 50%;
  margin-right: 8px;
  background: var(--text-muted);
  flex-shrink: 0;
}

.td-dot.completed {
  background: var(--ok);
}

.td-dot.failed {
  background: var(--danger);
}

.td-dot.in_progress,
.td-dot.pending {
  background: var(--warn);
}

.td-verb {
  font-weight: 700;
}

.td-path {
  background: transparent;
  border: none;
  padding: 0;
  font: inherit;
  color: var(--text-primary);
  cursor: pointer;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  min-width: 0;
}

.td-path:hover:not(:disabled) {
  text-decoration: underline;
}

.td-path:disabled {
  cursor: default;
}

.td-stat {
  margin-left: 8px;
  font-size: 11px;
}

.td-stat.add {
  color: var(--ok);
}

.td-stat.del {
  color: var(--danger);
}

.td-summary {
  color: var(--text-muted);
  padding-left: 15px;
}

.td-body {
  margin-left: 15px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-canvas);
  overflow-x: auto;
  padding: 4px 0;
}

.td-row {
  display: flex;
  min-width: max-content;
  white-space: pre;
}

.td-row.add {
  background: color-mix(in srgb, var(--ok) 18%, transparent);
}

.td-row.del {
  background: color-mix(in srgb, var(--danger) 18%, transparent);
}

.td-num {
  width: 48px;
  flex-shrink: 0;
  text-align: right;
  padding-right: 8px;
  color: var(--text-muted);
  user-select: none;
}

.td-sign {
  width: 16px;
  flex-shrink: 0;
  color: var(--text-muted);
  user-select: none;
}

.td-row.add .td-sign {
  color: var(--ok);
}

.td-row.del .td-sign {
  color: var(--danger);
}

.td-code {
  padding-right: 12px;
}

.td-gap {
  color: var(--text-muted);
  font-style: italic;
}
</style>
