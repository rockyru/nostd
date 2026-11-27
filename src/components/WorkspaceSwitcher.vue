<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref } from 'vue';
import { useWorkspaceStore } from '../stores/workspace';
import { useAgentsStore } from '../stores/agents';
import type { AgentSessionState, WorkspaceGroup, WorkspaceGroupRepo } from '../ipc/types';
import { repoForPath } from '../utils/repoScope';
import { dependencyOrder, wouldCreateCycle } from '../utils/repoDependencies';
import WorkspacePortability from './WorkspacePortability.vue';

const emit = defineEmits<{ (e: 'switched'): void }>();

const store = useWorkspaceStore();
const agents = useAgentsStore();

const open = ref(false);
const managing = ref(false);
const creating = ref(false);
const newName = ref('');
const renamingId = ref<string | null>(null);
const renameValue = ref('');
const confirmDeleteId = ref<string | null>(null);
const rootEl = ref<HTMLElement | null>(null);
const editingRepoId = ref<string | null>(null);
const draftDeps = ref<string[]>([]);
const draftRole = ref('');
const draftBranch = ref('');
const createInput = ref<HTMLInputElement | null>(null);

const ACTIVE_STATES: AgentSessionState[] = [
  'starting',
  'auth-required',
  'ready',
  'running',
  'awaiting-approval',
];

/** Live agent sessions whose working directory belongs to one of the workspace's repositories. */
function activeAgentCount(g: WorkspaceGroup): number {
  return agents.sessions.filter(
    (s) =>
      ACTIVE_STATES.includes(s.state) && repoForPath(g.repos, s.workdir) !== null,
  ).length;
}

function plural(n: number, word: string, many = `${word}s`): string {
  return `${n} ${n === 1 ? word : many}`;
}

const currentPath = computed(() => store.workspace?.canonicalPath ?? null);
const triggerLabel = computed(() => store.activeGroup?.name ?? 'No workspace');

function changesOf(repoId: string): number {
  return store.repoStatuses[repoId]?.entries.length ?? 0;
}

/** Recently opened folders that aren't in the current workspace yet. */
const otherRecent = computed(() => {
  const inGroup = new Set(store.activeGroup?.repos.map((r) => r.canonicalPath) ?? []);
  return store.recentWorkspaces.filter((w) => !inGroup.has(w.canonicalPath)).slice(0, 5);
});

const repoNames = computed(
  () => new Map(store.activeGroup?.repos.map((r) => [r.workspaceId, r.name]) ?? []),
);

/** Dependencies-first order of the active workspace, shown once any dependency is declared. */
const orderLabel = computed(() => {
  const repos = store.activeGroup?.repos ?? [];
  if (!repos.some((r) => r.dependsOn.length)) return null;
  const o = dependencyOrder(repos);
  return o ? o.layers.map((l) => l.map((id) => repoNames.value.get(id) ?? id).join(' + ')).join(' → ') : null;
});

function startEditDeps(r: WorkspaceGroupRepo): void {
  if (editingRepoId.value === r.workspaceId) {
    editingRepoId.value = null;
    return;
  }
  editingRepoId.value = r.workspaceId;
  draftDeps.value = [...r.dependsOn];
  draftRole.value = r.role ?? '';
  draftBranch.value = r.defaultBranch ?? '';
}

/** Ticking this would close a cycle given the current draft. */
function blocksCycle(repoId: string, candidateId: string): boolean {
  if (draftDeps.value.includes(candidateId)) return false;
  const repos = (store.activeGroup?.repos ?? []).map((r) =>
    r.workspaceId === repoId ? { ...r, dependsOn: draftDeps.value } : r,
  );
  return wouldCreateCycle(repos, repoId, candidateId);
}

function toggleDep(id: string): void {
  draftDeps.value = draftDeps.value.includes(id)
    ? draftDeps.value.filter((d) => d !== id)
    : [...draftDeps.value, id];
}

async function saveDeps(): Promise<void> {
  const id = editingRepoId.value;
  if (!id) return;
  const ok = await store.updateRepository(id, {
    role: draftRole.value.trim() || null,
    defaultBranch: draftBranch.value.trim() || null,
    dependsOn: draftDeps.value,
  });
  if (ok) editingRepoId.value = null;
}

function close(): void {
  open.value = false;
  editingRepoId.value = null;
  managing.value = false;
  creating.value = false;
  renamingId.value = null;
  confirmDeleteId.value = null;
}

function toggle(): void {
  if (open.value) close();
  else {
    open.value = true;
    void store.refreshWorkspaceGroups().then(() => store.refreshRepoStatuses());
  }
}

async function pickGroup(id: string): Promise<void> {
  if (managing.value) return;
  close();
  if (id !== store.activeGroupId) {
    await store.switchWorkspaceGroup(id);
    emit('switched');
  }
}

async function pickRepo(workspaceId: string, path: string): Promise<void> {
  close();
  if (path !== currentPath.value) {
    await store.switchRepository(workspaceId);
    emit('switched');
  }
}

async function addRecent(path: string): Promise<void> {
  close();
  await store.addRepositoryPath(path);
  emit('switched');
}

async function addRepo(): Promise<void> {
  close();
  await store.addRepositoryDialog();
  emit('switched');
}

async function startCreate(): Promise<void> {
  creating.value = true;
  newName.value = '';
  await nextTick();
  createInput.value?.focus();
}

async function submitCreate(): Promise<void> {
  const name = newName.value.trim();
  if (!name) return;
  const g = await store.createWorkspaceGroup(name);
  creating.value = false;
  if (g) {
    // A new workspace starts empty: ask for its first repository right away.
    close();
    await store.addRepositoryDialog();
    emit('switched');
  }
}

function onPortableCreated(): void {
  close();
  emit('switched');
}

function startRename(g: WorkspaceGroup): void {
  renamingId.value = g.id;
  renameValue.value = g.name;
}

async function submitRename(): Promise<void> {
  const id = renamingId.value;
  const name = renameValue.value.trim();
  if (id && name) await store.renameWorkspaceGroup(id, name);
  renamingId.value = null;
}

async function deleteGroup(id: string): Promise<void> {
  if (confirmDeleteId.value !== id) {
    confirmDeleteId.value = id;
    return;
  }
  confirmDeleteId.value = null;
  const wasActive = id === store.activeGroupId;
  await store.deleteWorkspaceGroup(id);
  if (wasActive && store.activeGroupId) {
    await store.switchWorkspaceGroup(store.activeGroupId);
    emit('switched');
  }
}

function onDocPointer(ev: PointerEvent): void {
  if (open.value && rootEl.value && !rootEl.value.contains(ev.target as Node)) close();
}

function onKey(ev: KeyboardEvent): void {
  if (open.value && ev.key === 'Escape') close();
}

onMounted(() => {
  document.addEventListener('pointerdown', onDocPointer);
  document.addEventListener('keydown', onKey);
});
onBeforeUnmount(() => {
  document.removeEventListener('pointerdown', onDocPointer);
  document.removeEventListener('keydown', onKey);
});
</script>

<template>
  <div ref="rootEl" class="ws-switcher">
    <button
      type="button"
      class="ws-trigger"
      data-testid="workspace-switcher"
      :aria-expanded="open"
      aria-haspopup="true"
      title="Switch workspace"
      @click="toggle"
    >
      <svg class="ws-icon" width="14" height="14" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" aria-hidden="true">
        <path d="M4 7h16M4 12h16M6 17h12" />
      </svg>
      <span class="ws-name">{{ triggerLabel }}</span>
      <svg width="12" height="12" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" aria-hidden="true">
        <path d="m6 9 6 6 6-6" />
      </svg>
    </button>

    <div v-if="open" class="ws-panel" role="menu" data-testid="workspace-panel">
      <div class="ws-section-title">Workspaces</div>
      <div
        v-for="g in store.workspaceGroups"
        :key="g.id"
        class="ws-row"
        :class="{ active: g.id === store.activeGroupId }"
        data-testid="workspace-row"
      >
        <template v-if="renamingId === g.id">
          <input
            v-model="renameValue"
            class="ws-input"
            aria-label="Workspace name"
            maxlength="80"
            @keydown.enter.prevent="submitRename"
            @keydown.escape.stop="renamingId = null"
            @blur="submitRename"
          />
        </template>
        <button v-else type="button" class="ws-row-main" role="menuitem" @click="pickGroup(g.id)">
          <span class="ws-row-name">{{ g.name }}</span>
          <span class="ws-row-meta">
            {{ plural(g.repos.length, 'repository', 'repositories') }} ·
            {{ plural(activeAgentCount(g), 'active agent') }}
          </span>
        </button>
        <span v-if="!managing && g.id === store.activeGroupId" class="ws-check" aria-label="Current">✓</span>
        <span v-if="managing && renamingId !== g.id" class="ws-manage">
          <button type="button" class="ws-link" @click="startRename(g)">Rename</button>
          <button
            type="button"
            class="ws-link danger"
            :title="'Removes the workspace only; folders, tabs and agents are kept'"
            @click="deleteGroup(g.id)"
          >
            {{ confirmDeleteId === g.id ? 'Confirm delete' : 'Delete' }}
          </button>
        </span>
      </div>
      <div v-if="store.workspaceGroups.length === 0" class="ws-empty">No workspaces yet.</div>

      <template v-if="store.activeGroup">
        <div class="ws-divider" />
        <div class="ws-section-title">Repositories · {{ store.activeGroup.name }}</div>
        <div
          v-for="r in store.activeGroup.repos"
          :key="r.workspaceId"
          class="ws-row"
          :class="{ active: r.canonicalPath === currentPath }"
          data-testid="repository-row"
        >
          <button
            type="button"
            class="ws-row-main"
            role="menuitem"
            :title="r.canonicalPath"
            @click="pickRepo(r.workspaceId, r.canonicalPath)"
          >
            <span class="ws-row-name">
              {{ r.name }}<span v-if="r.role" class="ws-role">{{ r.role }}</span>
            </span>
            <span v-if="r.dependsOn.length" class="ws-row-meta" data-testid="repository-depends-on">
              depends on {{ r.dependsOn.map((d) => repoNames.get(d) ?? d).join(', ') }}
            </span>
            <span v-if="store.repoStatuses[r.workspaceId]?.isRepo" class="ws-row-meta">
              ⑂ {{ store.repoStatuses[r.workspaceId]?.branch ?? 'detached' }}
              <span :class="changesOf(r.workspaceId) ? 'ws-changes' : 'ws-clean'">
                {{ changesOf(r.workspaceId) ? plural(changesOf(r.workspaceId), 'change') : 'Clean' }}
              </span>
            </span>
          </button>
          <button
            v-if="managing"
            type="button"
            class="ws-link"
            data-testid="edit-dependencies"
            :aria-expanded="editingRepoId === r.workspaceId"
            @click="startEditDeps(r)"
          >
            Dependencies
          </button>
          <button
            v-if="managing"
            type="button"
            class="ws-link danger"
            title="Remove from this workspace (the folder is not touched)"
            @click="store.removeRepository(r.workspaceId)"
          >
            Remove
          </button>
        </div>
        <form
          v-if="managing && editingRepoId"
          class="ws-deps"
          data-testid="dependency-editor"
          @submit.prevent="saveDeps"
        >
          <div class="ws-section-title subtle">
            {{ repoNames.get(editingRepoId) }} depends on
          </div>
          <template v-for="o in store.activeGroup.repos" :key="o.workspaceId">
            <label
              v-if="o.workspaceId !== editingRepoId"
              class="ws-dep"
              :title="blocksCycle(editingRepoId, o.workspaceId) ? 'Would create a dependency cycle' : ''"
            >
              <input
                type="checkbox"
                :checked="draftDeps.includes(o.workspaceId)"
                :disabled="blocksCycle(editingRepoId, o.workspaceId)"
                @change="toggleDep(o.workspaceId)"
              />
              {{ o.name }}
            </label>
          </template>
          <div class="ws-dep-fields">
            <input v-model="draftRole" class="ws-input" placeholder="Role (e.g. api)" aria-label="Role" maxlength="40" />
            <input
              v-model="draftBranch"
              class="ws-input"
              placeholder="Default branch"
              aria-label="Default branch"
              maxlength="200"
            />
          </div>
          <div class="ws-dep-actions">
            <button type="submit" class="ws-link" data-testid="save-dependencies">Save</button>
            <button type="button" class="ws-link" @click="editingRepoId = null">Cancel</button>
          </div>
        </form>
        <div v-if="orderLabel" class="ws-order" data-testid="dependency-order" title="Dependencies first; repositories joined by + can run in parallel">
          Order: {{ orderLabel }}
        </div>
        <button type="button" class="ws-action" data-testid="add-repository" @click="addRepo">
          + Add repository
        </button>
        <template v-if="otherRecent.length">
          <div class="ws-section-title subtle">Add a recent folder</div>
          <button
            v-for="w in otherRecent"
            :key="w.id"
            type="button"
            class="ws-action subtle"
            :title="w.canonicalPath"
            @click="addRecent(w.canonicalPath)"
          >
            + {{ w.name }}
          </button>
        </template>
      </template>

      <div class="ws-divider" />
      <form v-if="creating" class="ws-create" @submit.prevent="submitCreate">
        <input
          ref="createInput"
          v-model="newName"
          class="ws-input"
          placeholder="Workspace name"
          aria-label="New workspace name"
          maxlength="80"
          data-testid="new-workspace-name"
          @keydown.escape.stop="creating = false"
        />
        <button type="submit" class="ws-link" :disabled="!newName.trim()">Create</button>
      </form>
      <button v-else type="button" class="ws-action" data-testid="create-workspace" @click="startCreate">
        + Create workspace
      </button>
      <WorkspacePortability @created="onPortableCreated" />
      <button type="button" class="ws-action" @click="managing = !managing">
        {{ managing ? 'Done managing' : '⚙ Manage workspaces' }}
      </button>
    </div>
  </div>
</template>

<style scoped>
.ws-switcher {
  position: relative;
}

.ws-trigger {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  max-width: 240px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 6px;
  padding: 4px 8px;
  font-size: 12px;
  cursor: pointer;
}

.ws-trigger:hover {
  border-color: var(--border-strong);
}

.ws-icon {
  color: var(--accent);
  flex-shrink: 0;
}

.ws-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.ws-panel {
  position: absolute;
  top: calc(100% + 6px);
  left: 0;
  z-index: 50;
  width: 340px;
  max-height: 70vh;
  overflow-y: auto;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-elevated, var(--bg-surface));
  box-shadow: 0 12px 32px rgb(0 0 0 / 35%);
}

.ws-section-title,
.ws-panel :deep(.ws-section-title) {
  padding: 6px 8px 4px;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--text-secondary);
}

.ws-section-title.subtle,
.ws-panel :deep(.ws-section-title.subtle) {
  text-transform: none;
  letter-spacing: 0;
}

.ws-row {
  display: flex;
  align-items: center;
  gap: 6px;
  border-radius: 6px;
  padding-right: 8px;
}

.ws-row.active {
  background: color-mix(in srgb, var(--accent) 14%, transparent);
}

.ws-row-main {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  align-items: flex-start;
  gap: 2px;
  border: none;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 8px;
  text-align: left;
  cursor: pointer;
  border-radius: 6px;
}

.ws-row-main:hover {
  background: var(--bg-hover, rgb(127 127 127 / 10%));
}

.ws-row-name {
  font-size: 12.5px;
  font-weight: 500;
}

.ws-row-meta {
  font-size: 11px;
  color: var(--text-secondary);
}

.ws-changes {
  margin-left: 6px;
  color: var(--warning, #d6a64a);
}

.ws-clean {
  margin-left: 6px;
}

.ws-check {
  color: var(--accent);
}

.ws-manage {
  display: inline-flex;
  gap: 6px;
}

.ws-divider {
  height: 1px;
  margin: 6px 0;
  background: var(--border-subtle);
}

.ws-action,
.ws-panel :deep(.ws-action) {
  display: block;
  width: 100%;
  border: none;
  background: transparent;
  color: var(--text-primary);
  padding: 6px 8px;
  text-align: left;
  font-size: 12px;
  cursor: pointer;
  border-radius: 6px;
}

.ws-action.subtle,
.ws-panel :deep(.ws-action.subtle) {
  color: var(--text-secondary);
}

.ws-action:hover,
.ws-panel :deep(.ws-action:hover) {
  background: var(--bg-hover, rgb(127 127 127 / 10%));
}

.ws-link,
.ws-panel :deep(.ws-link) {
  border: none;
  background: transparent;
  color: var(--accent);
  font-size: 11px;
  cursor: pointer;
  padding: 2px 4px;
}

.ws-link.danger,
.ws-panel :deep(.ws-link.danger) {
  color: var(--danger, #e5484d);
}

.ws-link:disabled,
.ws-panel :deep(.ws-link:disabled) {
  opacity: 0.5;
  cursor: default;
}

.ws-create {
  display: flex;
  gap: 6px;
  padding: 4px 8px;
}

.ws-input,
.ws-panel :deep(.ws-input) {
  flex: 1;
  min-width: 0;
  margin: 4px 8px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-primary);
  border-radius: 5px;
  padding: 4px 6px;
  font-size: 12px;
}

.ws-create .ws-input {
  margin: 0;
}

.ws-role {
  margin-left: 6px;
  padding: 0 5px;
  border-radius: 4px;
  font-size: 10px;
  font-weight: 500;
  color: var(--text-secondary);
  background: var(--bg-hover, rgb(127 127 127 / 12%));
}

.ws-deps {
  margin: 4px 0;
  padding: 4px 0 6px;
  border-radius: 6px;
  background: var(--bg-hover, rgb(127 127 127 / 8%));
}

.ws-dep {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 2px 10px;
  font-size: 12px;
  color: var(--text-primary);
}

.ws-dep-fields {
  display: flex;
}

.ws-dep-actions {
  display: flex;
  justify-content: flex-end;
  gap: 6px;
  padding: 0 8px;
}

.ws-order {
  padding: 4px 8px;
  font-size: 11px;
  color: var(--text-secondary);
}

.ws-empty {
  padding: 6px 8px;
  font-size: 12px;
  color: var(--text-secondary);
}
</style>
