<script setup lang="ts">
/**
 * SC-08: "nostd context package" in the session inspector's Context tab.
 * Builds a deterministic package for the session's repository, lists its
 * evidence and, on request, renders it as a composer text attachment.
 * Nothing is sent to a provider from here.
 */
import { computed, onBeforeUnmount, onMounted, ref, shallowRef, watch } from 'vue';
import {
  contextIndexCancel,
  contextIndexStatus,
  contextPackageRender,
  contextRetrieve,
  formatIpcError,
} from '../../ipc/client';
import type { ContextManifest, ContextRepoIndexStatus, ContextStrategy } from '../../ipc/types';
import { formatContextIndexState } from '../../utils/contextIndex';
import {
  MAX_CONTEXT_QUERY_CHARS,
  MAX_EVIDENCE_ROWS,
  contextAttachmentName,
  formatContextStrategy,
  formatContextWarning,
  formatEvidenceLocation,
  formatExcludedCounts,
  formatPackageTokens,
  formatReasonCode,
  isInsufficientBudget,
  parseExplicitPaths,
} from '../../utils/contextPackage';

const props = defineProps<{
  /** Workspace (group) id. */
  workspaceId: string | null;
  /** Repository the session runs in. */
  repoId: string | null;
  repoName: string | null;
  strategy: ContextStrategy;
  /** The session's last user prompt (prefills the query). */
  lastPrompt: string;
}>();

const emit = defineEmits<{
  (e: 'open-evidence', repoId: string, relativePath: string, line: number): void;
  (e: 'attach', name: string, content: string): void;
}>();

const indexRow = ref<ContextRepoIndexStatus | null>(null);
const indexLoaded = ref(false);
const query = ref('');
const queryEdited = ref(false);
const pathsText = ref('');
const includeDiff = ref(false);
const building = ref(false);
const attaching = ref(false);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
// Manifest is metadata only, but keep it out of deep reactivity.
const manifest = shallowRef<ContextManifest | null>(null);
let currentOp: string | null = null;

const indexed = computed(
  () =>
    !!indexRow.value &&
    indexRow.value.enabled &&
    indexRow.value.generation > 0 &&
    indexRow.value.status !== 'not_indexed',
);
const indexLabel = computed(() => {
  const row = indexRow.value;
  if (!indexed.value || !row) return 'Not indexed; enable in Settings → Context index';
  return formatContextIndexState(row);
});
const explicitPaths = computed(() => parseExplicitPaths(pathsText.value));
const canBuild = computed(
  () =>
    !!props.workspaceId &&
    !!props.repoId &&
    !building.value &&
    (props.strategy === 'manual'
      ? explicitPaths.value.length > 0
      : query.value.trim().length > 0 || explicitPaths.value.length > 0),
);
const rows = computed(() => manifest.value?.evidence.slice(0, MAX_EVIDENCE_ROWS) ?? []);
const hiddenRows = computed(() =>
  Math.max(0, (manifest.value?.evidence.length ?? 0) - MAX_EVIDENCE_ROWS),
);
const excludedText = computed(() =>
  manifest.value ? formatExcludedCounts(manifest.value.excludedCounts) : [],
);

async function refreshIndex(): Promise<void> {
  indexRow.value = null;
  indexLoaded.value = false;
  const ws = props.workspaceId;
  const repo = props.repoId;
  if (!ws || !repo) {
    indexLoaded.value = true;
    return;
  }
  try {
    const status = await contextIndexStatus(ws);
    if (props.workspaceId !== ws || props.repoId !== repo) return;
    indexRow.value = status.repos.find((r) => r.repoId === repo) ?? null;
  } catch {
    indexRow.value = null;
  } finally {
    indexLoaded.value = true;
  }
}

watch(
  () => props.lastPrompt,
  (text) => {
    if (!queryEdited.value) query.value = text.slice(0, MAX_CONTEXT_QUERY_CHARS);
  },
  { immediate: true },
);

/** Drops (and cancels) an in-flight build; its result is ignored. */
function abandonBuild(): void {
  const op = currentOp;
  currentOp = null;
  building.value = false;
  if (op) void contextIndexCancel(op).catch(() => undefined);
}

watch(
  () => [props.workspaceId, props.repoId],
  () => {
    abandonBuild();
    manifest.value = null;
    error.value = null;
    notice.value = null;
    void refreshIndex();
  },
);

onMounted(() => {
  void refreshIndex();
});

onBeforeUnmount(abandonBuild);

function onQueryInput(ev: Event): void {
  query.value = (ev.target as HTMLTextAreaElement).value;
  queryEdited.value = true;
}

async function build(): Promise<void> {
  const ws = props.workspaceId;
  const repo = props.repoId;
  if (!ws || !repo || !canBuild.value) return;
  building.value = true;
  error.value = null;
  notice.value = null;
  const opId = crypto.randomUUID();
  currentOp = opId;
  try {
    const m = await contextRetrieve({
      workspaceId: ws,
      repoIds: [repo],
      purpose: 'implement',
      query: query.value.slice(0, MAX_CONTEXT_QUERY_CHARS),
      strategy: props.strategy,
      explicitPaths: explicitPaths.value,
      includeDiff: includeDiff.value,
      opId,
    });
    if (currentOp === opId) manifest.value = m;
  } catch (err) {
    if (currentOp !== opId) return;
    const msg = formatIpcError(err);
    error.value = isInsufficientBudget(msg)
      ? 'Insufficient budget: the required AGENTS.md / CLAUDE.md instructions do not fit. Nothing was truncated.'
      : msg;
  } finally {
    if (currentOp === opId) {
      currentOp = null;
      building.value = false;
    }
  }
}

async function cancel(): Promise<void> {
  const op = currentOp;
  if (!op) return;
  currentOp = null;
  building.value = false;
  notice.value = 'Canceled.';
  try {
    await contextIndexCancel(op);
  } catch {
    // Already finished.
  }
}

async function attach(): Promise<void> {
  const m = manifest.value;
  if (!m || attaching.value) return;
  const ws = m.workspaceId;
  attaching.value = true;
  error.value = null;
  try {
    const text = await contextPackageRender(ws, m.packageId);
    emit('attach', contextAttachmentName(m), text);
    notice.value = 'Attached to the composer. Nothing is sent until you press Send.';
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    attaching.value = false;
  }
}
</script>

<template>
  <section class="insp-section insp-divider-top ctxpkg" aria-label="nostd context package" data-testid="context-package">
    <div class="ctxpkg-title">nostd context package</div>

    <div class="ctxpkg-row">
      <span class="ctxpkg-key">Index</span>
      <span class="ctxpkg-val" data-testid="context-package-index" :title="repoName ?? undefined">
        {{ indexLoaded ? indexLabel : 'Checking…' }}
      </span>
    </div>
    <div class="ctxpkg-row">
      <span class="ctxpkg-key">Strategy</span>
      <span class="ctxpkg-val" data-testid="context-package-strategy">{{ formatContextStrategy(strategy) }}</span>
    </div>

    <label class="ctxpkg-label" for="ctxpkg-query">Query</label>
    <textarea
      id="ctxpkg-query"
      class="ctxpkg-input"
      rows="3"
      :maxlength="MAX_CONTEXT_QUERY_CHARS"
      :value="query"
      placeholder="What the agent should work on"
      @input="onQueryInput"
    />
    <label class="ctxpkg-label" for="ctxpkg-paths">
      Paths <span class="ctxpkg-hint">(optional, repository-relative, comma separated)</span>
    </label>
    <input
      id="ctxpkg-paths"
      v-model="pathsText"
      class="ctxpkg-input"
      type="text"
      spellcheck="false"
      placeholder="src/main.ts, docs/design.md"
    />
    <label class="ctxpkg-check">
      <input v-model="includeDiff" type="checkbox" :disabled="strategy === 'manual'" />
      Include working-tree diff
    </label>

    <div class="ctxpkg-actions">
      <button
        type="button"
        class="ctxpkg-btn primary"
        data-testid="context-package-build"
        :disabled="!canBuild"
        @click="build"
      >
        {{ building ? 'Building…' : 'Build' }}
      </button>
      <button v-if="building" type="button" class="ctxpkg-btn" @click="cancel">Cancel</button>
      <button
        v-if="manifest && !building"
        type="button"
        class="ctxpkg-btn"
        data-testid="context-package-attach"
        :disabled="attaching || manifest.evidence.length === 0"
        @click="attach"
      >
        Attach to next prompt
      </button>
    </div>

    <div v-if="error" class="ctxpkg-msg danger" role="alert">{{ error }}</div>
    <div v-if="notice" class="ctxpkg-msg" role="status">{{ notice }}</div>

    <template v-if="manifest">
      <div class="ctxpkg-row">
        <span class="ctxpkg-key">Estimated</span>
        <span class="ctxpkg-val mono" data-testid="context-package-tokens">{{ formatPackageTokens(manifest) }}</span>
      </div>
      <p class="ctxpkg-note">
        Estimate ({{ manifest.tokenizerId }}), not a provider count. The provider may still read
        other files on its own.
      </p>
      <ul v-if="manifest.warnings.length" class="ctxpkg-warnings" aria-label="Package warnings">
        <li v-for="(w, i) in manifest.warnings" :key="i">Warning: {{ formatContextWarning(w) }}</li>
      </ul>
      <div v-if="excludedText.length" class="ctxpkg-row" data-testid="context-package-excluded">
        <span class="ctxpkg-key">Excluded</span>
        <span class="ctxpkg-val wrap">{{ excludedText.join(' · ') }}</span>
      </div>
      <div v-if="manifest.evidence.length === 0" class="ctxpkg-empty">No evidence matched.</div>
      <ul v-else class="ctxpkg-list" aria-label="Selected evidence" data-testid="context-package-evidence">
        <li v-for="e in rows" :key="`${e.repoId}:${e.relativePath}:${e.startLine}:${e.kind}`">
          <button
            type="button"
            class="ctxpkg-item"
            :title="`Open ${e.relativePath} at line ${e.startLine}`"
            @click="emit('open-evidence', e.repoId, e.relativePath, e.startLine)"
          >
            <span class="ctxpkg-loc mono">{{ formatEvidenceLocation(e) }}</span>
            <span class="ctxpkg-meta">
              <span v-if="e.stale" class="ctxpkg-stale">stale</span>
              <span v-for="r in e.reasonCodes" :key="r" class="ctxpkg-chip">{{ formatReasonCode(r) }}</span>
              <span class="ctxpkg-tok mono">~{{ e.estimatedTokens }}</span>
            </span>
          </button>
        </li>
      </ul>
      <div v-if="hiddenRows > 0" class="ctxpkg-empty">{{ hiddenRows }} more not shown.</div>
    </template>
  </section>
</template>

<style scoped>
.ctxpkg {
  gap: 8px;
}

.ctxpkg-title {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.ctxpkg-row {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
  min-width: 0;
}

.ctxpkg-key {
  color: var(--text-muted);
  flex-shrink: 0;
}

.ctxpkg-val {
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  text-align: right;
  min-width: 0;
}

.ctxpkg-val.wrap {
  white-space: normal;
}

.mono {
  font-family: var(--font-mono);
  font-size: 11px;
}

.ctxpkg-label {
  font-size: 11px;
  color: var(--text-secondary);
}

.ctxpkg-hint {
  color: var(--text-muted);
}

.ctxpkg-input {
  width: 100%;
  box-sizing: border-box;
  resize: vertical;
  padding: 5px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  font-size: 12px;
}

.ctxpkg-input:focus-visible {
  outline: none;
  border-color: var(--accent-border);
}

.ctxpkg-check {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  color: var(--text-secondary);
}

.ctxpkg-actions {
  display: flex;
  flex-wrap: wrap;
  gap: 6px;
}

.ctxpkg-btn {
  padding: 3px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}

.ctxpkg-btn.primary {
  border-color: var(--accent-border);
  background: var(--accent-subtle);
}

.ctxpkg-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}

.ctxpkg-btn:disabled {
  opacity: 0.55;
  cursor: default;
}

.ctxpkg-msg {
  font-size: 11px;
  color: var(--text-secondary);
}

.ctxpkg-msg.danger {
  color: var(--danger);
}

.ctxpkg-note,
.ctxpkg-empty {
  margin: 0;
  font-size: 11px;
  color: var(--text-muted);
}

.ctxpkg-warnings {
  margin: 0;
  padding: 0;
  list-style: none;
  font-size: 11px;
  color: var(--warn);
  display: flex;
  flex-direction: column;
  gap: 3px;
}

.ctxpkg-list {
  margin: 0;
  padding: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  max-height: 320px;
  overflow-y: auto;
}

.ctxpkg-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  width: 100%;
  padding: 4px 6px;
  border: none;
  border-radius: 4px;
  background: transparent;
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
}

.ctxpkg-item:hover,
.ctxpkg-item:focus-visible {
  background: var(--bg-hover);
  outline: none;
}

.ctxpkg-loc {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ctxpkg-meta {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 4px;
  font-size: 10px;
  color: var(--text-muted);
}

.ctxpkg-chip {
  padding: 0 5px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
}

.ctxpkg-stale {
  padding: 0 5px;
  border: 1px solid var(--warn);
  border-radius: 3px;
  color: var(--warn);
}

.ctxpkg-tok {
  margin-left: auto;
  font-size: 10px;
}
</style>
