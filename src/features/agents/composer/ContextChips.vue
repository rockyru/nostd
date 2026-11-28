<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import type { AgentSessionEnvironment, PromptAttachment } from '../../../ipc/types';
import type { ChatAttachment } from '../../../utils/attachments';
import { useAgentsStore } from '../../../stores/agents';
import { useWorkspaceStore } from '../../../stores/workspace';
import { attachmentSrc, isImageAttachment } from '../../../utils/attachments';
import { usePopover } from './usePopover';

const props = defineProps<{
  /** Where the open chat runs; null before it has a session. */
  sessionEnv: AgentSessionEnvironment | null;
  hasSession: boolean;
  activeFile: { name: string; relativePath: string } | null;
  attachments: ChatAttachment[];
}>();

const emit = defineEmits<{
  (e: 'open-file', relativePath: string): void;
  (e: 'dismiss-file', relativePath: string): void;
  (e: 'view-attachment', attachment: PromptAttachment): void;
  (e: 'remove-attachment', id: string): void;
}>();

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const rootRef = ref<HTMLElement | null>(null);
const { open, toggle, close, onKeydown } = usePopover(rootRef);

const repos = computed(() => workspace.activeGroup?.repos ?? []);

// Forget a repository choice that no longer belongs to the current workspace.
watch(
  () => [workspace.activeGroupId, repos.value.length],
  () => {
    const id = agents.newSessionRepoId;
    if (id && !repos.value.some((r) => r.workspaceId === id)) agents.setNewSessionRepoId(null);
  },
  { immediate: true },
);

function basename(p: string): string {
  const parts = p.split(/[\\/]/).filter(Boolean);
  return parts[parts.length - 1] ?? p;
}

/** The repository an open chat writes to (fixed for the session). */
const sessionRepo = computed(() => {
  const env = props.sessionEnv;
  if (!props.hasSession || !env || !env.isRepo) return null;
  const match = repos.value.find((r) => r.canonicalPath === env.workspaceRoot);
  return {
    name: match?.name ?? basename(env.workspaceRoot),
    branch: env.branch,
    isolated: env.isolated,
  };
});

/** Before a chat starts you can pick its repository when the workspace has several. */
const canPickRepo = computed(() => !props.hasSession && repos.value.length > 1);
const pickedRepoId = computed(() => agents.newSessionRepoId ?? workspace.focusedRepoId ?? null);
const pickedRepoName = computed(
  () => repos.value.find((r) => r.workspaceId === pickedRepoId.value)?.name ?? 'Repository',
);

function pickRepo(id: string): void {
  close();
  // The focused repository is the default (null): the backend uses the open folder.
  agents.setNewSessionRepoId(id !== workspace.focusedRepoId ? id : null);
}

const visible = computed(
  () => Boolean(sessionRepo.value) || canPickRepo.value || Boolean(props.activeFile) || props.attachments.length > 0,
);

defineExpose({ visible });
</script>

<template>
  <div v-if="visible" class="cmp-context" aria-label="Context for this message">
    <span
      v-if="sessionRepo"
      class="cmp-chip static"
      data-testid="composer-repo-scope"
      :title="`This chat works in ${sessionRepo.name}${sessionRepo.branch ? ` on ${sessionRepo.branch}` : ''}${sessionRepo.isolated ? ' (isolated worktree)' : ''}. Start a new session to use another repository.`"
    >
      <svg class="cmp-icon" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
        <g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
          <circle cx="4.5" cy="3.5" r="1.5" />
          <circle cx="4.5" cy="12.5" r="1.5" />
          <circle cx="11.5" cy="5.5" r="1.5" />
          <path d="M4.5 5v6M11.5 7c0 2.5-3 3-7 4" />
        </g>
      </svg>
      <span class="cmp-chip-label">{{ sessionRepo.name }}</span>
      <span v-if="sessionRepo.branch" class="cmp-chip-sub cmp-chip-label cmp-collapsible">{{ sessionRepo.branch }}</span>
    </span>

    <div v-else-if="canPickRepo" ref="rootRef" class="cmp-pop-wrap" @keydown="onKeydown">
      <button
        type="button"
        class="cmp-chip"
        data-testid="composer-repo-scope"
        aria-haspopup="listbox"
        :aria-expanded="open"
        :aria-label="`Repository for this chat: ${pickedRepoName}`"
        @click="toggle"
      >
        <svg class="cmp-icon" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
            <circle cx="4.5" cy="3.5" r="1.5" />
            <circle cx="4.5" cy="12.5" r="1.5" />
            <circle cx="11.5" cy="5.5" r="1.5" />
            <path d="M4.5 5v6M11.5 7c0 2.5-3 3-7 4" />
          </g>
        </svg>
        <span class="cmp-chip-label">{{ pickedRepoName }}</span>
        <svg class="cmp-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
          <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </button>
      <div v-if="open" class="cmp-menu" role="listbox" aria-label="Repository">
        <button
          v-for="r in repos"
          :key="r.workspaceId"
          type="button"
          role="option"
          class="cmp-menu-item"
          :class="{ active: r.workspaceId === pickedRepoId }"
          :aria-selected="r.workspaceId === pickedRepoId"
          @click="pickRepo(r.workspaceId)"
        >
          <span class="cmp-menu-copy">
            <span class="cmp-menu-title">{{ r.name }}</span>
            <span v-if="r.workspaceId === workspace.focusedRepoId" class="cmp-menu-sub">Focused repository</span>
          </span>
        </button>
      </div>
    </div>

    <span v-if="activeFile" class="cmp-chip cmp-file-chip">
      <button
        type="button"
        class="cmp-file-open"
        :title="`Open ${activeFile.relativePath} in Split Editor`"
        @click="emit('open-file', activeFile.relativePath)"
      >
        {{ activeFile.name }}
      </button>
      <button
        type="button"
        class="cmp-file-remove"
        title="Dismiss file chip"
        aria-label="Dismiss file chip"
        @click="emit('dismiss-file', activeFile.relativePath)"
      >
        ×
      </button>
    </span>

    <span v-for="att in attachments" :key="att.id" class="cmp-chip cmp-file-chip">
      <button
        v-if="att.kind === 'binary'"
        type="button"
        class="cmp-file-open"
        :title="`View ${att.name}`"
        @click="emit('view-attachment', att.file)"
      >
        <img v-if="isImageAttachment(att.file)" class="cmp-file-thumb" :src="attachmentSrc(att.file)" :alt="att.name" />
        <span v-else class="cmp-file-badge">PDF</span>
        <span class="cmp-chip-label">{{ att.name }}</span>
      </button>
      <span v-else class="cmp-file-open">{{ att.name }}</span>
      <button
        type="button"
        class="cmp-file-remove"
        title="Remove attachment"
        aria-label="Remove attachment"
        @click="emit('remove-attachment', att.id)"
      >
        ×
      </button>
    </span>
  </div>
</template>

<style scoped>
.cmp-context {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}

.cmp-file-chip {
  gap: 4px;
  max-width: 220px;
  padding: 0 4px 0 8px;
  cursor: default;
}

.cmp-file-open {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  min-width: 0;
  padding: 0;
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 11px;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  cursor: pointer;
}

.cmp-file-open:hover {
  color: var(--text-primary);
}

.cmp-file-thumb {
  flex: none;
  width: 18px;
  height: 18px;
  border-radius: 3px;
  object-fit: cover;
}

.cmp-file-badge {
  flex: none;
  padding: 1px 3px;
  border-radius: 3px;
  background: var(--accent-muted);
  color: var(--text-primary);
  font-size: 9px;
  font-weight: 600;
}

.cmp-file-remove {
  flex: none;
  padding: 0 3px;
  border: none;
  border-radius: 3px;
  background: transparent;
  color: var(--text-muted);
  font-size: 13px;
  line-height: 1;
  cursor: pointer;
}

.cmp-file-remove:hover {
  color: var(--text-primary);
  background: var(--bg-surface);
}
</style>
