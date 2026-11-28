<script setup lang="ts">
import { computed, onMounted, ref, shallowRef, watch } from 'vue';
import type { SpeckitDiscovery, SpeckitImportPreview } from '../../ipc/types';
import { formatIpcError, speckitDiscover, speckitImport, speckitImportPreview } from '../../ipc/client';
import { useWorkspaceStore } from '../../stores/workspace';
import { shortHash } from '../../utils/specs';
import {
  CONVENTION_NOTE,
  VERDICT_LABEL,
  cliLabel,
  countsText,
  expectedHashes,
  importTargets,
  importableFeatures,
  previewStatusLabel,
  usesConvention,
} from '../../utils/speckit';

const props = defineProps<{ workspaceId: string }>();
const emit = defineEmits<{ close: []; imported: [count: number] }>();

const workspace = useWorkspaceStore();
const repos = computed(() => workspace.activeGroup?.repos ?? []);
const repoId = ref(workspace.focusedRepoId ?? repos.value[0]?.workspaceId ?? '');
const discovery = shallowRef<SpeckitDiscovery | null>(null);
const preview = shallowRef<SpeckitImportPreview | null>(null);
const chosen = ref<string[]>([]);
const busy = ref(false);
const confirming = ref(false);
const error = ref<string | null>(null);
const done = ref<string | null>(null);

const importable = computed(() => (discovery.value ? importableFeatures(discovery.value) : []));
const targets = computed(() => importTargets(preview.value, chosen.value));

async function step(op: () => Promise<void>): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  try {
    await op();
    error.value = null;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

function discover(): Promise<void> {
  return step(async () => {
    discovery.value = null;
    preview.value = null;
    confirming.value = false;
    done.value = null;
    if (!repoId.value) return;
    const d = await speckitDiscover(props.workspaceId, repoId.value);
    discovery.value = d;
    chosen.value = importableFeatures(d).slice(0, 1);
  });
}

onMounted(() => void discover());
watch(repoId, () => void discover());
watch(
  chosen,
  () => {
    preview.value = null;
    confirming.value = false;
  },
  { deep: true },
);

function runPreview(): Promise<void> {
  return step(async () => {
    if (!chosen.value.length) return;
    preview.value = await speckitImportPreview(props.workspaceId, repoId.value, [...chosen.value]);
  });
}

function runImport(): Promise<void> {
  return step(async () => {
    const p = preview.value;
    if (!p || !targets.value.length) return;
    const list = [...targets.value];
    const r = await speckitImport(props.workspaceId, repoId.value, list, expectedHashes(p, list), p.patterns, p.patternsDigest);
    confirming.value = false;
    preview.value = null;
    const n = r.filter((x) => x.changed).length;
    done.value = `Imported ${n} of ${r.length} feature${r.length === 1 ? '' : 's'}. No files were written to the repository.`;
    emit('imported', n);
  });
}
</script>

<template>
  <section class="sk" role="dialog" aria-label="Import from Spec Kit" data-testid="speckit-dialog">
    <div class="sk-head">
      <span class="sk-title">Import from Spec Kit</span>
      <button type="button" class="sk-btn" @click="emit('close')">Close</button>
    </div>
    <p class="sk-hint">
      Reads <code>.specify/</code> and <code>specs/</code> without changing anything. Imported specs stay in their
      folders and open read-only here.
    </p>
    <select v-model="repoId" class="sk-input" aria-label="Repository to scan" :disabled="busy">
      <option v-for="r in repos" :key="r.workspaceId" :value="r.workspaceId">{{ r.name }}</option>
    </select>

    <div v-if="busy && !discovery" class="sk-hint">Scanning…</div>
    <template v-if="discovery">
      <div class="sk-row">
        <span class="sk-chip" :data-tone="discovery.verdict" data-testid="speckit-verdict">
          {{ VERDICT_LABEL[discovery.verdict] }}
        </span>
        <span class="sk-meta" data-testid="speckit-cli">{{ cliLabel(discovery.cli) }}</span>
      </div>
      <p v-if="!discovery.specifyDir" class="sk-hint" data-testid="speckit-absent">
        This repository has no <code>.specify/</code> folder, so it does not use Spec Kit. Native specs work without
        Spec Kit.
      </p>
      <template v-else>
        <div class="sk-meta" data-testid="speckit-constitution">
          Constitution:
          <template v-if="discovery.constitution?.sha256">
            present · {{ discovery.constitution.sizeBytes }} bytes ·
            <code :title="discovery.constitution.sha256">{{ shortHash(discovery.constitution.sha256) }}</code>
          </template>
          <template v-else-if="discovery.constitution">not readable ({{ discovery.constitution.status }})</template>
          <template v-else>not found</template>
        </div>
        <div class="sk-meta" data-testid="speckit-active">
          Active feature:
          <template v-if="discovery.featureJson?.resolvedRelDir">{{ discovery.featureJson.resolvedRelDir }}</template>
          <template v-else-if="discovery.featureJson?.featureDirectory">
            {{ discovery.featureJson.featureDirectory }} (invalid, not followed)
          </template>
          <template v-else-if="discovery.featureJson">none recorded</template>
          <template v-else>no feature.json</template>
        </div>
      </template>
      <ul v-if="discovery.diagnostics.length" class="sk-list" aria-label="Discovery diagnostics">
        <li v-for="(d, i) in discovery.diagnostics" :key="i" class="sk-meta">
          {{ d.severity === 'warning' ? 'Warning' : 'Info' }}: {{ d.message }}
        </li>
      </ul>

      <fieldset v-if="discovery.features.length" class="sk-features">
        <legend class="sk-sub">Features</legend>
        <label v-for="f in discovery.features" :key="f.relDir" class="sk-feature" data-testid="speckit-feature">
          <input
            v-model="chosen"
            type="checkbox"
            :value="f.relDir"
            :disabled="busy || !importable.includes(f.relDir)"
            :aria-label="`Select ${f.relDir}`"
          />
          <span class="sk-name">{{ f.name }}</span>
          <span class="sk-chip" :data-tone="f.verdict">{{ VERDICT_LABEL[f.verdict] }}</span>
          <span v-if="f.active" class="sk-chip">Active</span>
          <span class="sk-meta">{{ f.files.map((x) => x.name).join(', ') || 'no known files' }}</span>
        </label>
      </fieldset>
      <div v-else-if="discovery.specifyDir" class="sk-hint">No feature folders under <code>specs/</code>.</div>

      <div v-if="discovery.features.length" class="sk-row">
        <button
          type="button"
          class="sk-btn"
          :disabled="busy || !chosen.length"
          data-testid="speckit-preview"
          @click="runPreview"
        >
          Preview import
        </button>
      </div>
    </template>

    <ul v-if="preview" class="sk-list" aria-label="Import preview" data-testid="speckit-preview-list">
      <li v-for="f in preview.features" :key="f.relDir" class="sk-pv" data-testid="speckit-preview-row">
        <div class="sk-row">
          <span class="sk-name">{{ f.title }}</span>
          <span class="sk-chip">{{ previewStatusLabel(f) }}</span>
        </div>
        <div class="sk-meta">{{ f.relDir }} · {{ countsText(f) }}</div>
        <div v-if="usesConvention(f)" class="sk-meta">FR-, SC- and T ids: {{ CONVENTION_NOTE }}.</div>
        <div v-for="c in f.conflicts" :key="c.relPath" class="sk-warn" data-testid="speckit-conflict">
          {{ c.relPath }} changed since the last import ({{ shortHash(c.indexedHash) }} →
          {{ c.currentHash ? shortHash(c.currentHash) : 'removed' }}); importing replaces the indexed copy.
        </div>
        <div v-for="(d, i) in f.diagnostics.filter((x) => x.code !== 'unverified_convention')" :key="i" class="sk-meta">
          {{ d.message }}
        </div>
      </li>
    </ul>
    <div v-if="preview" class="sk-row">
      <span v-if="!targets.length" class="sk-meta">Nothing to import: the chosen features are already up to date.</span>
      <button
        v-else-if="!confirming"
        type="button"
        class="sk-btn primary"
        :disabled="busy"
        data-testid="speckit-import"
        @click="confirming = true"
      >
        Import {{ targets.length }}…
      </button>
      <template v-else>
        <span class="sk-meta">Index {{ targets.length }} feature(s) in nostd? Files in the repository are not changed.</span>
        <button type="button" class="sk-btn primary" :disabled="busy" data-testid="speckit-import-confirm" @click="runImport">
          Import
        </button>
        <button type="button" class="sk-btn" @click="confirming = false">Cancel</button>
      </template>
    </div>

    <p v-if="done" class="sk-meta" role="status" data-testid="speckit-done">{{ done }}</p>
    <p v-if="error" class="sk-error" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
.sk {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  min-width: 0;
}
.sk-head,
.sk-row {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  min-width: 0;
}
.sk-head {
  justify-content: space-between;
}
.sk-title {
  font-weight: 600;
}
.sk-sub {
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
  padding: 0;
}
.sk-hint,
.sk-meta,
.sk-warn,
.sk-error {
  margin: 0;
  font-size: 11px;
  overflow-wrap: anywhere;
}
.sk-hint {
  color: var(--text-secondary);
}
.sk-meta {
  color: var(--text-muted);
}
.sk-warn {
  color: var(--warn);
}
.sk-error {
  color: var(--danger);
}
.sk-input {
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  padding: 4px 6px;
}
.sk-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.sk-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.sk-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.sk-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}
.sk-features {
  border: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}
.sk-feature {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  padding: 3px 4px;
  border-radius: 5px;
}
.sk-feature:hover {
  background: var(--bg-hover);
}
.sk-name {
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
}
.sk-chip {
  flex: none;
  padding: 0 6px;
  border-radius: 9px;
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 10.5px;
  line-height: 16px;
  white-space: nowrap;
}
.sk-chip[data-tone='supported'] {
  color: var(--status-completed);
}
.sk-chip[data-tone='partial'] {
  color: var(--warn);
}
.sk-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.sk-pv {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px 0;
  border-top: 1px solid var(--border-subtle);
}
</style>
