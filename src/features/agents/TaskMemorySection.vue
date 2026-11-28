<script setup lang="ts">
/**
 * SC-14: task checkpoints (resume facts + "next steps") and memory
 * proposals from a task (pending until approved in the inspector).
 */
import { ref, shallowRef, watch } from 'vue';
import type { MemoryKind, SnapshotRestore, TaskDetail } from '../../ipc/types';
import { formatIpcError, memoryCreate, snapshotCreate, snapshotRestore } from '../../ipc/client';
import { MEMORY_INPUT_KINDS, MEMORY_KIND_LABEL, memoryChangedTick } from '../../utils/memory';

const props = defineProps<{ task: TaskDetail }>();

const note = ref('');
const restored = shallowRef<SnapshotRestore | null>(null);
const busy = ref(false);
const error = ref<string | null>(null);
const notice = ref<string | null>(null);
const proposing = ref(false);
const kind = ref<Exclude<MemoryKind, 'checkpoint'>>('decision');
const body = ref('');

watch(
  () => props.task.id,
  () => {
    restored.value = null;
    notice.value = null;
    error.value = null;
  },
);

async function act(op: () => Promise<void>): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  error.value = null;
  try {
    await op();
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

function save(): Promise<void> {
  return act(async () => {
    await snapshotCreate(props.task.workspaceId, props.task.id, note.value);
    note.value = '';
    restored.value = null;
    memoryChangedTick.value += 1;
    notice.value = 'Checkpoint saved.';
  });
}

function restore(): Promise<void> {
  return act(async () => {
    restored.value = await snapshotRestore(props.task.workspaceId, props.task.id);
    notice.value = restored.value.checkpoint ? null : 'No checkpoint yet for this task.';
  });
}

function propose(): Promise<void> {
  return act(async () => {
    await memoryCreate(props.task.workspaceId, {
      repoId: props.task.primaryRepoId ?? null,
      kind: kind.value,
      body: body.value,
      taskId: props.task.id,
      propose: true,
    });
    body.value = '';
    proposing.value = false;
    memoryChangedTick.value += 1;
    notice.value = 'Proposed. Approve it under Approved memory in the inspector Context tab.';
  });
}
</script>

<template>
  <section class="td-section" data-testid="task-memory">
    <div class="td-section-head"><span>Checkpoint and memory</span></div>
    <textarea
      v-model="note"
      class="tm-input"
      rows="2"
      placeholder="Next steps (optional, no secrets)"
      aria-label="Checkpoint next steps"
      data-testid="task-checkpoint-note"
    />
    <div class="tm-row">
      <button type="button" class="tm-btn" :disabled="busy" data-testid="task-checkpoint-save" @click="save">
        Save checkpoint
      </button>
      <button type="button" class="tm-btn" :disabled="busy" data-testid="task-checkpoint-restore" @click="restore">
        Restore latest
      </button>
      <button v-if="!proposing" type="button" class="tm-btn" :disabled="busy" @click="proposing = true">
        Propose memory…
      </button>
    </div>
    <div v-if="restored?.checkpoint" class="tm-box" data-testid="task-checkpoint">
      <pre class="tm-pre">{{ restored.checkpoint.body }}</pre>
      <ul v-if="restored.staleItems.length" class="tm-list" aria-label="Changed since the checkpoint">
        <li v-for="(s, i) in restored.staleItems" :key="i" class="tm-warn" data-testid="task-checkpoint-stale">
          Stale: {{ s }}
        </li>
      </ul>
      <div v-else class="tm-meta">Nothing changed since this checkpoint.</div>
    </div>
    <form v-if="proposing" class="tm-form" @submit.prevent="propose">
      <select v-model="kind" class="tm-input" aria-label="Proposed memory kind">
        <option v-for="k in MEMORY_INPUT_KINDS" :key="k" :value="k">{{ MEMORY_KIND_LABEL[k] }}</option>
      </select>
      <textarea v-model="body" class="tm-input" rows="2" aria-label="Proposed memory text" />
      <div class="tm-row">
        <button type="submit" class="tm-btn primary" :disabled="busy || !body.trim()">Propose</button>
        <button type="button" class="tm-btn" @click="proposing = false">Cancel</button>
      </div>
    </form>
    <div v-if="notice" class="tm-meta" role="status">{{ notice }}</div>
    <p v-if="error" class="tm-err" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
.td-section {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding-top: 6px;
  border-top: 1px solid var(--border-subtle);
}
.td-section-head {
  display: flex;
  justify-content: space-between;
  color: var(--text-secondary);
  font-size: 11px;
  font-weight: 600;
}
.tm-row {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.tm-form,
.tm-box {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.tm-input {
  width: 100%;
  min-width: 0;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  font-size: 11.5px;
  padding: 4px 6px;
  resize: vertical;
}
.tm-pre {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 10.5px;
  white-space: pre-wrap;
  overflow-wrap: anywhere;
  color: var(--text-secondary);
  background: var(--bg-input);
  border-radius: 5px;
  padding: 4px 6px;
}
.tm-list {
  list-style: none;
  margin: 0;
  padding: 0;
}
.tm-meta {
  color: var(--text-muted);
  font-size: 11px;
}
.tm-warn {
  color: var(--warn);
  font-size: 11px;
}
.tm-err {
  margin: 0;
  color: var(--danger);
  font-size: 11.5px;
}
.tm-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.tm-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.tm-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.tm-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}

.tm-btn:focus-visible,
.tm-input:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
