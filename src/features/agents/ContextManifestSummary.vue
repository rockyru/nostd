<script setup lang="ts">
/**
 * Manifest summary of a nostd context package (SC-08, reused by SC-09):
 * estimate, warnings, excluded counts and the evidence list. Metadata only.
 */
import { computed } from 'vue';
import type { ContextManifest } from '../../ipc/types';
import {
  MAX_EVIDENCE_ROWS,
  formatContextWarning,
  formatEvidenceLocation,
  formatExcludedCounts,
  formatPackageTokens,
  formatReasonCode,
  formatTaskContextMeta,
  isMandatorySpecItem,
} from '../../utils/contextPackage';

const props = defineProps<{ manifest: ContextManifest }>();

const emit = defineEmits<{
  (e: 'open-evidence', repoId: string, relativePath: string, line: number): void;
}>();

const rows = computed(() => props.manifest.evidence.slice(0, MAX_EVIDENCE_ROWS));
const hiddenRows = computed(() => Math.max(0, props.manifest.evidence.length - MAX_EVIDENCE_ROWS));
const excludedText = computed(() => formatExcludedCounts(props.manifest.excludedCounts));
const taskLine = computed(() => formatTaskContextMeta(props.manifest));
</script>

<template>
  <div class="ctxpkg-summary">
    <div v-if="taskLine" class="ctxpkg-row" data-testid="context-package-task">
      <span class="ctxpkg-key">Built from</span>
      <span class="ctxpkg-val wrap mono">{{ taskLine }}</span>
    </div>
    <div class="ctxpkg-row">
      <span class="ctxpkg-key">Items</span>
      <span class="ctxpkg-val" data-testid="context-package-count">{{ manifest.evidence.length }}</span>
    </div>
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
            <span v-if="isMandatorySpecItem(e)" class="ctxpkg-chip strong">mandatory</span>
            <span v-if="e.stale" class="ctxpkg-stale">stale</span>
            <span v-for="r in e.reasonCodes" :key="r" class="ctxpkg-chip">{{ formatReasonCode(r) }}</span>
            <span class="ctxpkg-tok mono">~{{ e.estimatedTokens }}</span>
          </span>
        </button>
      </li>
    </ul>
    <div v-if="hiddenRows > 0" class="ctxpkg-empty">{{ hiddenRows }} more not shown.</div>
  </div>
</template>

<style scoped>
.ctxpkg-summary {
  display: flex;
  flex-direction: column;
  gap: 8px;
  min-width: 0;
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
  overflow-wrap: anywhere;
}

.mono {
  font-family: var(--font-mono);
  font-size: 11px;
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

.ctxpkg-chip.strong {
  border-color: var(--border-strong);
  color: var(--text-secondary);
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

/* SC-16: visible keyboard focus on every control. */
button:focus-visible,
input:focus-visible,
select:focus-visible,
textarea:focus-visible,
summary:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
