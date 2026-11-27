<script setup lang="ts">
import { computed, onMounted, ref } from 'vue';
import { useWorkspaceStore } from '../stores/workspace';
import {
  applyWorkspaceImport,
  deleteWorkspaceTemplate,
  exportWorkspace,
  formatIpcError,
  instantiateWorkspaceTemplate,
  listWorkspaceTemplates,
  pickFolder,
  pickWorkspaceFile,
  previewWorkspaceImport,
  saveWorkspaceTemplate,
} from '../ipc/client';
import type { WorkspaceGroup, WorkspaceImportPreview, WorkspaceTemplate } from '../ipc/types';
import { commonParent, importSummary, statusLabel, templateLocations } from '../utils/workspacePortable';

const emit = defineEmits<{ (e: 'created'): void }>();
const store = useWorkspaceStore();

const message = ref<string | null>(null);
const error = ref<string | null>(null);
const busy = ref(false);
const templates = ref<WorkspaceTemplate[]>([]);

const importFile = ref<string | null>(null);
const preview = ref<WorkspaceImportPreview | null>(null);
const summary = computed(() => (preview.value ? importSummary(preview.value.repositories) : null));

const template = ref<WorkspaceTemplate | null>(null);
const templateName = ref('');
const picked = ref<Record<string, string | undefined>>({});
const pickedCount = computed(() =>
  template.value ? templateLocations(template.value.repositories, picked.value).length : 0,
);

async function run(fn: () => Promise<void>): Promise<void> {
  busy.value = true;
  error.value = null;
  message.value = null;
  try {
    await fn();
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

async function refreshTemplates(): Promise<void> {
  try {
    templates.value = await listWorkspaceTemplates();
  } catch {
    templates.value = [];
  }
}

async function openCreated(g: WorkspaceGroup): Promise<void> {
  await store.refreshWorkspaceGroups();
  await store.switchWorkspaceGroup(g.id);
  emit('created');
}

function exportFile(): Promise<void> {
  return run(async () => {
    const g = store.activeGroup;
    if (!g) return;
    const suggestion = commonParent(g.repos.map((r) => r.canonicalPath)) ?? undefined;
    const dir = await pickFolder('Folder that contains every repository', suggestion);
    if (!dir) return;
    const res = await exportWorkspace(g.id, dir);
    message.value = `Wrote ${res.path} (${res.repositories} repositories)`;
  });
}

function startImport(): Promise<void> {
  return run(async () => {
    const file = await pickWorkspaceFile();
    if (!file) return;
    preview.value = await previewWorkspaceImport(file);
    importFile.value = file;
  });
}

function cancelImport(): void {
  preview.value = null;
  importFile.value = null;
}

function confirmImport(): Promise<void> {
  return run(async () => {
    if (!importFile.value || !preview.value) return;
    const g = await applyWorkspaceImport(importFile.value, preview.value.name);
    cancelImport();
    await openCreated(g);
  });
}

function saveTemplate(): Promise<void> {
  return run(async () => {
    const g = store.activeGroup;
    if (!g) return;
    const t = await saveWorkspaceTemplate(g.id, g.name);
    message.value = `Saved template "${t.name}"`;
    await refreshTemplates();
  });
}

function startTemplate(t: WorkspaceTemplate): void {
  template.value = t;
  templateName.value = t.name;
  picked.value = {};
}

function locate(id: string, name: string): Promise<void> {
  return run(async () => {
    const dir = await pickFolder(`Locate ${name}`);
    if (dir) picked.value = { ...picked.value, [id]: dir };
  });
}

function createFromTemplate(): Promise<void> {
  return run(async () => {
    const t = template.value;
    if (!t || !templateName.value.trim()) return;
    const g = await instantiateWorkspaceTemplate(
      t.id,
      templateName.value.trim(),
      templateLocations(t.repositories, picked.value),
    );
    template.value = null;
    await openCreated(g);
  });
}

function removeTemplate(id: string): Promise<void> {
  return run(async () => {
    await deleteWorkspaceTemplate(id);
    await refreshTemplates();
  });
}

onMounted(refreshTemplates);
</script>

<template>
  <div class="wp" data-testid="workspace-portability">
    <div v-if="preview && summary" class="wp-box" data-testid="import-preview">
      <div class="wp-title">Import "{{ preview.name }}"</div>
      <div class="wp-meta" :title="preview.basePath">Relative to {{ preview.basePath }}</div>
      <div
        v-for="r in preview.repositories"
        :key="r.id"
        class="wp-repo"
        :class="r.status"
        data-testid="import-repo"
      >
        <span class="wp-name">{{ r.name }}<span v-if="r.role" class="wp-role">{{ r.role }}</span></span>
        <span class="wp-path" :title="r.resolvedPath ?? r.path">{{ r.resolvedPath ?? r.path }}</span>
        <span class="wp-status">{{ statusLabel(r.status) }}</span>
      </div>
      <div v-if="summary.missing" class="wp-meta">
        {{ summary.missing }} not found and will be skipped.
      </div>
      <div v-if="summary.droppedDependencies.length" class="wp-meta">
        Dropped dependencies: {{ summary.droppedDependencies.join(', ') }}
      </div>
      <div class="wp-actions">
        <button
          type="button"
          class="ws-link"
          data-testid="confirm-import"
          :disabled="busy || summary.found === 0"
          @click="confirmImport"
        >
          Create workspace ({{ summary.found }})
        </button>
        <button type="button" class="ws-link" @click="cancelImport">Cancel</button>
      </div>
    </div>

    <div v-else-if="template" class="wp-box" data-testid="template-form">
      <div class="wp-title">New workspace from "{{ template.name }}"</div>
      <input v-model="templateName" class="ws-input" aria-label="Workspace name" maxlength="80" />
      <div v-for="r in template.repositories" :key="r.id" class="wp-repo" data-testid="template-repo">
        <span class="wp-name">{{ r.name }}<span v-if="r.role" class="wp-role">{{ r.role }}</span></span>
        <span class="wp-path" :title="picked[r.id]">{{ picked[r.id] ?? 'Not located' }}</span>
        <button type="button" class="ws-link" data-testid="locate-repo" :disabled="busy" @click="locate(r.id, r.name)">
          Locate…
        </button>
      </div>
      <div class="wp-actions">
        <button
          type="button"
          class="ws-link"
          data-testid="create-from-template"
          :disabled="busy || pickedCount === 0 || !templateName.trim()"
          @click="createFromTemplate"
        >
          Create workspace ({{ pickedCount }})
        </button>
        <button type="button" class="ws-link" @click="template = null">Cancel</button>
      </div>
    </div>

    <template v-else>
      <template v-if="store.activeGroup">
        <button type="button" class="ws-action" data-testid="export-workspace" :disabled="busy" @click="exportFile">
          ⇪ Export workspace.json…
        </button>
        <button type="button" class="ws-action" data-testid="save-template" :disabled="busy" @click="saveTemplate">
          ☐ Save as template
        </button>
      </template>
      <button type="button" class="ws-action" data-testid="import-workspace" :disabled="busy" @click="startImport">
        ⇩ Import workspace.json…
      </button>
      <template v-if="templates.length">
        <div class="ws-section-title subtle">New from template</div>
        <div v-for="t in templates" :key="t.id" class="wp-template" data-testid="template-row">
          <button type="button" class="ws-action subtle" @click="startTemplate(t)">
            + {{ t.name }} ({{ t.repositories.length }})
          </button>
          <button type="button" class="ws-link danger" title="Delete template" @click="removeTemplate(t.id)">✕</button>
        </div>
      </template>
    </template>
    <div v-if="message" class="wp-meta" data-testid="portability-message">{{ message }}</div>
    <div v-if="error" class="wp-error" role="alert" data-testid="portability-error">{{ error }}</div>
  </div>
</template>

<style scoped>
.wp-box {
  display: flex;
  flex-direction: column;
  gap: 4px;
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
}
.wp-title {
  font-size: 12px;
  font-weight: 600;
}
.wp-meta {
  font-size: 11px;
  color: var(--text-muted);
  overflow-wrap: anywhere;
}
.wp-error {
  font-size: 11px;
  color: var(--danger, #e5484d);
  overflow-wrap: anywhere;
}
.wp-repo {
  display: grid;
  grid-template-columns: auto 1fr auto;
  gap: 6px;
  align-items: center;
  font-size: 12px;
}
.wp-repo.missing .wp-status,
.wp-repo.not-a-folder .wp-status {
  color: var(--danger, #e5484d);
}
.wp-path {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-muted);
  font-size: 11px;
}
.wp-role {
  margin-left: 4px;
  font-size: 10px;
  color: var(--text-muted);
}
.wp-actions,
.wp-template {
  display: flex;
  gap: 8px;
  align-items: center;
}
</style>
