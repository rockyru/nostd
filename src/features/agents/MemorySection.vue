<script setup lang="ts">
/**
 * SC-14: inspector "Approved memory" and "Pending proposals". Only
 * approved, non-stale records reach context packages. Records are short;
 * the list is bounded by the backend.
 */
import { computed, onMounted, ref, shallowRef, watch } from 'vue';
import type { MemoryKind, MemoryRecord } from '../../ipc/types';
import {
  formatIpcError,
  memoryApprove,
  memoryCreate,
  memoryDelete,
  memoryEdit,
  memoryList,
  memoryReject,
  memorySupersede,
} from '../../ipc/client';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  MAX_MEMORY_BYTES,
  MEMORY_INPUT_KINDS,
  MEMORY_KIND_LABEL,
  memoryBytes,
  memoryChangedTick,
  memoryOriginLabel,
  memorySourceLabel,
  splitMemory,
} from '../../utils/memory';

const workspace = useWorkspaceStore();
const wsId = computed(() => workspace.activeGroupId ?? '');
const records = shallowRef<MemoryRecord[]>([]);
const error = ref<string | null>(null);
const busy = ref(false);
const adding = ref(false);
const newKind = ref<Exclude<MemoryKind, 'checkpoint'>>('decision');
const newBody = ref('');
const editingId = ref<string | null>(null);
const editBody = ref('');
/** Approved records a new / approved one may contradict. */
const conflicts = shallowRef<{ id: string; with: MemoryRecord[] } | null>(null);

const lists = computed(() => splitMemory(records.value));
const tooLong = computed(() => memoryBytes(newBody.value) > MAX_MEMORY_BYTES);

async function load(): Promise<void> {
  if (!wsId.value) {
    records.value = [];
    return;
  }
  try {
    records.value = await memoryList(wsId.value);
    error.value = null;
  } catch (err) {
    error.value = formatIpcError(err);
  }
}

async function act(op: () => Promise<unknown>): Promise<void> {
  if (busy.value || !wsId.value) return;
  busy.value = true;
  try {
    await op();
    error.value = null;
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
  await load();
}

function add(): Promise<void> {
  return act(async () => {
    const r = await memoryCreate(wsId.value, { kind: newKind.value, body: newBody.value });
    newBody.value = '';
    adding.value = false;
    conflicts.value = r.conflicts.length ? { id: r.memory.id, with: r.conflicts } : null;
  });
}

function approve(m: MemoryRecord): Promise<void> {
  return act(async () => {
    const r = await memoryApprove(wsId.value, m.id);
    conflicts.value = r.conflicts.length ? { id: m.id, with: r.conflicts } : null;
  });
}

function supersede(oldId: string): Promise<void> {
  const c = conflicts.value;
  if (!c) return Promise.resolve();
  return act(async () => {
    await memorySupersede(wsId.value, c.id, oldId);
    const rest = c.with.filter((x) => x.id !== oldId);
    conflicts.value = rest.length ? { id: c.id, with: rest } : null;
  });
}

function startEdit(m: MemoryRecord): void {
  editingId.value = m.id;
  editBody.value = m.body;
}

function saveEdit(m: MemoryRecord): Promise<void> {
  return act(async () => {
    const r = await memoryEdit(wsId.value, m.id, editBody.value);
    editingId.value = null;
    conflicts.value = r.conflicts.length ? { id: m.id, with: r.conflicts } : null;
  });
}

onMounted(() => void load());
watch([wsId, memoryChangedTick], () => void load());
defineExpose({ load });
</script>

<template>
  <section class="insp-section mem" aria-label="Engineering memory" data-testid="memory-section">
    <div class="mem-head">
      <div class="mem-title">APPROVED MEMORY</div>
      <button
        v-if="!adding"
        type="button"
        class="mem-btn"
        :disabled="!wsId"
        data-testid="memory-add-open"
        @click="adding = true"
      >
        Add
      </button>
    </div>
    <form v-if="adding" class="mem-form" data-testid="memory-add-form" @submit.prevent="add">
      <select v-model="newKind" class="mem-input" aria-label="Memory kind">
        <option v-for="k in MEMORY_INPUT_KINDS" :key="k" :value="k">{{ MEMORY_KIND_LABEL[k] }}</option>
      </select>
      <textarea
        v-model="newBody"
        class="mem-input"
        rows="3"
        aria-label="Memory text"
        placeholder="A decision, convention or verified fact. No secrets."
      />
      <p v-if="tooLong" class="mem-warn">At most {{ MAX_MEMORY_BYTES }} bytes.</p>
      <div class="mem-row">
        <button
          type="submit"
          class="mem-btn primary"
          :disabled="busy || !newBody.trim() || tooLong"
          data-testid="memory-add-save"
        >
          Save
        </button>
        <button type="button" class="mem-btn" @click="adding = false">Cancel</button>
      </div>
    </form>

    <div v-if="conflicts" class="mem-conflict" role="alert" data-testid="memory-conflict">
      <span>This may contradict approved memory with the same kind and source:</span>
      <div v-for="c in conflicts.with" :key="c.id" class="mem-row">
        <span class="mem-body">{{ c.body }}</span>
        <button type="button" class="mem-btn" :disabled="busy" @click="supersede(c.id)">Supersede</button>
      </div>
      <button type="button" class="mem-btn" @click="conflicts = null">Keep both</button>
    </div>

    <div v-if="!lists.approved.length" class="mem-empty">No approved memory yet.</div>
    <ul v-else class="mem-list" aria-label="Approved memory">
      <li v-for="m in lists.approved" :key="m.id" class="mem-item" data-testid="memory-approved">
        <div class="mem-row">
          <span class="mem-chip">{{ MEMORY_KIND_LABEL[m.kind] }}</span>
          <span v-if="m.status === 'stale'" class="mem-chip warn" data-testid="memory-stale">Stale</span>
          <span class="mem-meta">{{ memoryOriginLabel(m) }}</span>
        </div>
        <template v-if="editingId === m.id">
          <textarea v-model="editBody" class="mem-input" rows="3" aria-label="Edit memory text" />
          <div class="mem-row">
            <button type="button" class="mem-btn primary" :disabled="busy || !editBody.trim()" @click="saveEdit(m)">
              Save
            </button>
            <button type="button" class="mem-btn" @click="editingId = null">Cancel</button>
          </div>
        </template>
        <div v-else class="mem-body">{{ m.body }}</div>
        <div v-if="memorySourceLabel(m)" class="mem-meta">{{ memorySourceLabel(m) }}</div>
        <div v-if="m.status === 'stale'" class="mem-warn">
          Not used in packages: {{ m.statusReason ?? 'source changed' }}.
        </div>
        <div class="mem-row">
          <button v-if="m.status === 'stale'" type="button" class="mem-btn" :disabled="busy" @click="approve(m)">
            Re-approve
          </button>
          <button v-if="editingId !== m.id" type="button" class="mem-btn" :disabled="busy" @click="startEdit(m)">
            Edit
          </button>
          <button
            type="button"
            class="mem-btn"
            :disabled="busy"
            :aria-label="`Delete memory: ${m.body.slice(0, 40)}`"
            @click="act(() => memoryDelete(wsId, m.id))"
          >
            Delete
          </button>
        </div>
      </li>
    </ul>

    <div class="mem-title mem-sub">PENDING PROPOSALS</div>
    <div v-if="!lists.pending.length" class="mem-empty">No pending proposals.</div>
    <ul v-else class="mem-list" aria-label="Pending proposals">
      <li v-for="m in lists.pending" :key="m.id" class="mem-item" data-testid="memory-pending">
        <div class="mem-row">
          <span class="mem-chip">{{ MEMORY_KIND_LABEL[m.kind] }}</span>
          <span class="mem-meta">{{ memoryOriginLabel(m) }}</span>
        </div>
        <template v-if="editingId === m.id">
          <textarea v-model="editBody" class="mem-input" rows="3" aria-label="Edit memory text" />
          <div class="mem-row">
            <button type="button" class="mem-btn primary" :disabled="busy || !editBody.trim()" @click="saveEdit(m)">
              Save
            </button>
            <button type="button" class="mem-btn" @click="editingId = null">Cancel</button>
          </div>
        </template>
        <div v-else class="mem-body">{{ m.body }}</div>
        <div v-if="memorySourceLabel(m)" class="mem-meta">{{ memorySourceLabel(m) }}</div>
        <div class="mem-row">
          <button
            type="button"
            class="mem-btn primary"
            :disabled="busy"
            data-testid="memory-approve"
            @click="approve(m)"
          >
            Approve
          </button>
          <button type="button" class="mem-btn" :disabled="busy" @click="act(() => memoryReject(wsId, m.id))">
            Reject
          </button>
          <button v-if="editingId !== m.id" type="button" class="mem-btn" :disabled="busy" @click="startEdit(m)">
            Edit
          </button>
          <button type="button" class="mem-btn" :disabled="busy" @click="act(() => memoryDelete(wsId, m.id))">
            Delete
          </button>
        </div>
      </li>
    </ul>
    <p v-if="error" class="mem-warn" role="alert">{{ error }}</p>
  </section>
</template>

<style scoped>
.mem {
  display: flex;
  flex-direction: column;
  gap: 6px;
}
.mem-head,
.mem-row {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  min-width: 0;
}
.mem-head {
  justify-content: space-between;
}
.mem-title {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}
.mem-empty {
  font-size: 11px;
  color: var(--text-muted);
}
.mem-sub {
  margin-top: 6px;
}
.mem-form,
.mem-conflict {
  display: flex;
  flex-direction: column;
  gap: 4px;
}
.mem-conflict {
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-hover);
  font-size: 11px;
  color: var(--warn);
}
.mem-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
}
.mem-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 5px 0;
  border-top: 1px solid var(--border-subtle);
}
.mem-body {
  font-size: 11.5px;
  color: var(--text-primary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}
.mem-meta {
  font-size: 10.5px;
  color: var(--text-muted);
  overflow-wrap: anywhere;
}
.mem-warn {
  margin: 0;
  font-size: 10.5px;
  color: var(--warn);
}
.mem-chip {
  padding: 0 6px;
  border-radius: 9px;
  border: 1px solid var(--border-subtle);
  color: var(--text-secondary);
  font-size: 10px;
  line-height: 15px;
}
.mem-chip.warn {
  color: var(--warn);
}
.mem-input {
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
.mem-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11px;
  padding: 2px 7px;
  cursor: pointer;
}
.mem-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.mem-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.mem-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}

.mem-btn:focus-visible,
.mem-input:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
