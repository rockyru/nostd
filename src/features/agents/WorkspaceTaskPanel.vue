<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import type { AgentProviderId, Orchestration } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useWorkspaceStore } from '../../stores/workspace';
import { useWorkspaceTasksStore } from '../../stores/workspaceTasks';
import { dependencyOrder } from '../../utils/repoDependencies';
import { planLayers, scheduleLayers, type WorkspaceTaskRepoState } from '../../utils/workspaceTask';
import { isChatProvider, providerShortLabel } from './providerInstall';
import WorkspaceTaskReview from './WorkspaceTaskReview.vue';

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const tasks = useWorkspaceTasksStore();

const group = computed(() => workspace.activeGroup);
const repos = computed(() => group.value?.repos ?? []);
const composing = ref(false);
const taskText = ref('');
const selected = ref<string[]>([]);
const provider = ref<AgentProviderId>(agents.preferredProvider);
const profileId = ref<string>('default');
const planned = ref<string[][] | null>(null);
const busy = ref(false);

const chatProviders = computed(() => agents.providers.filter((p) => p.enabled && isChatProvider(p)));
const profiles = computed(() => agents.profilesByProvider[provider.value] ?? []);

onMounted(() => void tasks.load());
watch(
  () => workspace.activeGroupId,
  () => void tasks.load(),
);
watch(provider, (p) => {
  profileId.value = agents.getActiveProfileId(p);
  void agents.loadProfiles(p);
});

function openComposer(): void {
  composing.value = true;
  planned.value = null;
  // Workspace tasks always use isolated worktrees, which need Git.
  selected.value = repos.value
    .filter((r) => workspace.repoIsGit(r.workspaceId))
    .map((r) => r.workspaceId);
  if (!chatProviders.value.some((p) => p.provider === provider.value) && chatProviders.value[0]) {
    provider.value = chatProviders.value[0].provider;
  }
  profileId.value = agents.getActiveProfileId(provider.value);
  void agents.loadProfiles(provider.value);
}

function repoName(id: string): string {
  return repos.value.find((r) => r.workspaceId === id)?.name ?? 'Removed repository';
}

function plan(): void {
  const order = dependencyOrder(repos.value);
  planned.value = order ? planLayers(order, selected.value) : null;
}

async function confirmStart(): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  try {
    const o = await tasks.start(
      taskText.value,
      planned.value?.flat() ?? selected.value,
      provider.value,
      profileId.value !== 'default' ? profileId.value : null,
    );
    if (o) {
      composing.value = false;
      taskText.value = '';
      planned.value = null;
    }
  } finally {
    busy.value = false;
  }
}

const STATE_LABEL: Record<WorkspaceTaskRepoState, string> = {
  pending: 'Pending',
  running: 'Running',
  waiting: 'Waiting for approval',
  done: 'Done',
  failed: 'Failed',
};

function blockedLayer(o: Orchestration): number | null {
  return scheduleLayers(o.repos, o.releasedLayer).blockedLayer;
}

function isLive(sessionId: string | null): boolean {
  return !!sessionId && agents.sessions.some((s) => s.id === sessionId);
}

function openRepoSession(sessionId: string): void {
  agents.openSession(sessionId);
  agents.showDashboard = true;
}
</script>

<template>
  <section v-if="repos.length > 1" class="wt" data-testid="workspace-tasks">
    <button
      v-if="!composing"
      type="button"
      class="wt-new"
      data-testid="workspace-task-new"
      @click="openComposer"
    >
      + Workspace task
    </button>

    <div v-else class="wt-compose" data-testid="workspace-task-compose">
      <textarea
        v-model="taskText"
        class="wt-text"
        rows="3"
        placeholder="One task for every selected repository…"
        aria-label="Workspace task"
        @input="planned = null"
      />
      <fieldset class="wt-repos">
        <legend>Repositories</legend>
        <label v-for="r in repos" :key="r.workspaceId" class="wt-check">
          <input
            v-model="selected"
            type="checkbox"
            :value="r.workspaceId"
            :disabled="!workspace.repoIsGit(r.workspaceId)"
            @change="planned = null"
          />
          <span>{{ r.name }}</span>
          <span v-if="!workspace.repoIsGit(r.workspaceId)" class="wt-non-git">not a Git repository</span>
        </label>
      </fieldset>
      <div class="wt-row">
        <select v-model="provider" aria-label="Provider" @change="planned = null">
          <option v-for="p in chatProviders" :key="p.provider" :value="p.provider">
            {{ providerShortLabel(p.provider) }}
          </option>
        </select>
        <select v-if="profiles.length > 1" v-model="profileId" aria-label="Profile">
          <option v-for="pr in profiles" :key="pr.id" :value="pr.id">{{ pr.label }}</option>
        </select>
      </div>

      <ol v-if="planned" class="wt-plan" data-testid="workspace-task-plan">
        <li v-for="(layer, i) in planned" :key="i">
          <span class="wt-step">Step {{ i + 1 }}</span>
          {{ layer.map(repoName).join(', ') }}
        </li>
      </ol>
      <p v-if="planned" class="wt-hint">
        Each repository gets its own agent in an isolated worktree. A step starts after every
        session of the previous step finished its turn. Tool approvals are still asked.
      </p>

      <div class="wt-row">
        <button
          v-if="!planned"
          type="button"
          class="wt-btn"
          :disabled="!taskText.trim() || selected.length === 0 || chatProviders.length === 0"
          @click="plan"
        >
          Plan
        </button>
        <button
          v-else
          type="button"
          class="wt-btn primary"
          :disabled="busy"
          data-testid="workspace-task-confirm"
          @click="confirmStart"
        >
          Confirm and start
        </button>
        <button type="button" class="wt-btn" @click="composing = false">Cancel</button>
      </div>
    </div>

    <p v-if="tasks.error" class="wt-error">{{ tasks.error }}</p>

    <div
      v-for="o in tasks.orchestrations"
      :key="o.id"
      class="wt-task"
      data-testid="workspace-task"
    >
      <div class="wt-task-head">
        <span class="wt-task-title" :title="o.task">{{ o.task }}</span>
        <button
          type="button"
          class="wt-x"
          title="Remove from list (sessions keep running)"
          aria-label="Remove workspace task"
          @click="tasks.remove(o.id)"
        >
          ×
        </button>
      </div>
      <ul class="wt-task-repos">
        <li v-for="r in o.repos" :key="r.repoId" class="wt-task-repo" :data-status="tasks.repoState(r)">
          <span class="wt-step">{{ r.layer + 1 }}</span>
          <span class="wt-repo-name">{{ repoName(r.repoId) }}</span>
          <span class="wt-status">{{ STATE_LABEL[tasks.repoState(r)] }}</span>
          <button
            v-if="isLive(r.sessionId)"
            type="button"
            class="wt-link"
            @click="openRepoSession(r.sessionId!)"
          >
            Open
          </button>
        </li>
      </ul>
      <button
        v-if="blockedLayer(o) !== null"
        type="button"
        class="wt-btn"
        title="Start the next step without waiting for the previous one"
        @click="tasks.continueAnyway(o.id)"
      >
        Continue anyway (step {{ blockedLayer(o)! + 1 }})
      </button>
      <WorkspaceTaskReview :orchestration="o" />
    </div>
  </section>
</template>

<style scoped>
.wt {
  display: flex;
  flex-direction: column;
  gap: 6px;
  font-size: 12px;
}
.wt-new,
.wt-btn {
  padding: 6px 10px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}
.wt-new {
  width: 100%;
}
.wt-btn.primary {
  border-color: var(--accent, var(--border-strong));
}
.wt-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.wt-compose,
.wt-task {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
}
.wt-text {
  width: 100%;
  box-sizing: border-box;
  resize: vertical;
  font: inherit;
  background: var(--bg-surface);
  color: var(--text-primary);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 6px;
}
.wt-repos {
  border: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-wrap: wrap;
  gap: 4px 10px;
}
.wt-repos legend {
  color: var(--text-secondary);
  font-size: 11px;
  margin-bottom: 2px;
}
.wt-non-git {
  color: var(--text-secondary);
  font-size: 10.5px;
}

.wt-check {
  display: flex;
  gap: 4px;
  align-items: center;
}
.wt-row {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}
.wt-plan {
  margin: 0;
  padding-left: 0;
  list-style: none;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.wt-step {
  display: inline-block;
  min-width: 14px;
  color: var(--text-secondary);
  font-size: 11px;
  margin-right: 4px;
}
.wt-hint,
.wt-error {
  margin: 0;
  font-size: 11px;
  color: var(--text-secondary);
}
.wt-error {
  color: var(--danger, #e5484d);
}
.wt-task-head {
  display: flex;
  justify-content: space-between;
  gap: 6px;
}
.wt-task-title {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-weight: 500;
}
.wt-x,
.wt-link {
  background: none;
  border: none;
  color: var(--text-secondary);
  cursor: pointer;
  padding: 0 2px;
  font-size: 11px;
}
.wt-link {
  text-decoration: underline;
}
.wt-task-repos {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}
.wt-task-repo {
  display: flex;
  gap: 6px;
  align-items: center;
}
.wt-repo-name {
  flex: 1;
  overflow: hidden;
  text-overflow: ellipsis;
}
.wt-status {
  color: var(--text-secondary);
  font-size: 11px;
}
.wt-task-repo[data-status='running'] .wt-status {
  color: var(--accent, inherit);
}
.wt-task-repo[data-status='waiting'] .wt-status {
  color: var(--warning, #f5a524);
}
.wt-task-repo[data-status='failed'] .wt-status {
  color: var(--danger, #e5484d);
}
</style>
