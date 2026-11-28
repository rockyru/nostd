<script setup lang="ts">
import { computed, onMounted, ref, watch } from 'vue';
import type { AgentProviderId, OrchestrationRepoStatus, TaskDetail } from '../../ipc/types';
import { taskRepoSetScope, formatIpcError } from '../../ipc/client';
import { useAgentsStore } from '../../stores/agents';
import { useReviewStore } from '../../stores/review';
import { useTasksStore } from '../../stores/tasks';
import { useWorkspaceStore } from '../../stores/workspace';
import { useWorkspaceTasksStore } from '../../stores/workspaceTasks';
import { canStartRun, TASK_RUN_STATE_LABEL } from '../../utils/tasks';
import { inScopeRepoIds, taskOrchestrationView } from '../../utils/taskOrchestration';
import { isChatProvider, providerShortLabel } from './providerInstall';

/**
 * Spec-driven multi-repository execution for one task (SC-12): start a
 * workspace task from it, then per-repository status, failures, affected
 * refs and recovery (retry, mark out of scope, continue).
 */
const props = defineProps<{ task: TaskDetail }>();

const agents = useAgentsStore();
const workspace = useWorkspaceStore();
const wt = useWorkspaceTasksStore();
const tasks = useTasksStore();
const reviews = useReviewStore();

// Orchestrations load with the Sessions view; load them here too.
onMounted(() => {
  if (!wt.orchestrations.length) void wt.load();
});

const names = computed<Record<string, string>>(() =>
  Object.fromEntries((workspace.activeGroup?.repos ?? []).map((r) => [r.workspaceId, r.name])),
);
const orchestration = computed(() => wt.forTask(props.task.id));
const view = computed(() =>
  orchestration.value ? taskOrchestrationView(props.task, orchestration.value, names.value) : null,
);
const inScope = computed(() => inScopeRepoIds(props.task));
const multiRepo = computed(() => props.task.repoIds.length > 1);
const integration = computed(() => reviews.integrationRunsFor(props.task.id));
const integrationOpen = computed(() =>
  integration.value.reduce((n, r) => n + reviews.openFindings(r).length, 0),
);

const chatProviders = computed(() => agents.providers.filter((p) => p.enabled && isChatProvider(p)));
const provider = ref<AgentProviderId>(agents.preferredProvider);
watch(
  chatProviders,
  (list) => {
    if (!list.some((p) => p.provider === provider.value) && list[0]) provider.value = list[0].provider;
  },
  { immediate: true },
);

const busy = ref(false);
const localError = ref<string | null>(null);
const scoping = ref<string | null>(null);
const reason = ref('');

async function guarded(op: () => Promise<unknown>): Promise<void> {
  if (busy.value) return;
  busy.value = true;
  localError.value = null;
  try {
    await op();
  } catch (err) {
    localError.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

function startWorkspaceTask(): void {
  void guarded(async () => {
    const profile = agents.getActiveProfileId(provider.value);
    await wt.startFromTask(props.task, provider.value, profile !== 'default' ? profile : null);
  });
}

function markOutOfScope(repoId: string): void {
  const why = reason.value.trim();
  if (!why) return;
  void guarded(async () => {
    const d = await taskRepoSetScope(props.task.workspaceId, props.task.id, props.task.revision, repoId, why);
    await tasks.select(d.id);
    scoping.value = null;
    reason.value = '';
  });
}

const STATUS_LABEL: Record<OrchestrationRepoStatus, string> = {
  pending: 'Pending',
  running: 'Running',
  done: 'Done',
  failed: 'Failed',
};
</script>

<template>
  <section v-if="multiRepo" class="td-section to" data-testid="task-orchestration">
    <div class="td-section-head"><span>Workspace task</span></div>

    <template v-if="!orchestration">
      <div class="td-meta">
        Runs this task with one isolated session per repository ({{ inScope.length }} in scope), layer by layer in
        dependency order. Gates are checked first; every repository keeps its own review and approval.
      </div>
      <div class="to-row">
        <select v-model="provider" aria-label="Provider for the workspace task" :disabled="busy">
          <option v-for="p in chatProviders" :key="p.provider" :value="p.provider">
            {{ providerShortLabel(p.provider) }}
          </option>
        </select>
        <button
          type="button"
          class="to-btn"
          data-testid="task-orchestration-start"
          :disabled="busy || !canStartRun(task.state) || inScope.length < 2 || !chatProviders.length"
          :title="canStartRun(task.state) ? undefined : 'Move the task to Ready first'"
          @click="startWorkspaceTask"
        >
          Start workspace task
        </button>
      </div>
    </template>

    <template v-else-if="view">
      <div class="td-meta" data-testid="task-orchestration-summary">{{ view.summary }}</div>
      <ul class="to-list">
        <li
          v-for="r in view.rows"
          :key="r.repoId"
          class="to-item"
          :class="{ failed: r.failed }"
          data-testid="task-orchestration-repo"
          :data-status="r.status"
        >
          <div class="to-row">
            <span class="to-step" aria-label="Layer">{{ r.layer + 1 }}</span>
            <span class="to-name">{{ r.name }}</span>
            <span class="to-chip" :data-tone="r.failed ? 'attention' : 'neutral'">
              {{ r.failed ? '✕ ' : '' }}{{ STATUS_LABEL[r.status] }}
            </span>
            <span v-if="r.runState" class="td-meta">run {{ TASK_RUN_STATE_LABEL[r.runState].toLowerCase() }}</span>
          </div>
          <div v-if="r.refs.length" class="td-meta to-refs" data-testid="task-orchestration-refs">
            {{ r.refs.join(' · ') }}
          </div>
          <div v-if="r.outOfScopeReason" class="td-meta" data-testid="task-orchestration-out-of-scope">
            Out of scope: {{ r.outOfScopeReason }}
          </div>
          <div v-if="r.canRetry || r.canMarkOutOfScope" class="to-row" role="group" :aria-label="`Recover ${r.name}`">
            <button
              v-if="r.canRetry"
              type="button"
              class="to-btn"
              data-testid="task-orchestration-retry"
              :disabled="busy"
              @click="guarded(() => wt.retry(orchestration!.id, r.repoId))"
            >
              Retry
            </button>
            <template v-if="r.canMarkOutOfScope">
              <template v-if="scoping === r.repoId">
                <input
                  v-model="reason"
                  class="to-input"
                  type="text"
                  maxlength="500"
                  placeholder="Why is it out of scope?"
                  aria-label="Reason"
                  @keydown.enter.prevent="markOutOfScope(r.repoId)"
                />
                <button
                  type="button"
                  class="to-btn"
                  data-testid="task-orchestration-scope-confirm"
                  :disabled="busy || !reason.trim()"
                  @click="markOutOfScope(r.repoId)"
                >
                  Mark out of scope
                </button>
                <button type="button" class="to-link" @click="scoping = null">Cancel</button>
              </template>
              <button
                v-else
                type="button"
                class="to-btn"
                data-testid="task-orchestration-scope"
                :disabled="busy"
                @click="
                  scoping = r.repoId;
                  reason = '';
                "
              >
                Out of scope…
              </button>
            </template>
          </div>
        </li>
      </ul>
      <div v-if="view.blockedLayer !== null" class="to-row">
        <span class="td-meta">Step {{ view.blockedLayer + 1 }} waits for earlier repositories.</span>
        <button
          type="button"
          class="to-btn"
          data-testid="task-orchestration-continue"
          :disabled="busy"
          @click="guarded(() => wt.continueAnyway(orchestration!.id))"
        >
          Continue
        </button>
      </div>
      <div v-if="integration.length" class="td-meta" data-testid="task-orchestration-integration">
        Integration review: {{ integrationOpen }} open finding{{ integrationOpen === 1 ? '' : 's' }} recorded against
        this task.
      </div>
    </template>
    <p v-if="localError ?? wt.error" class="tasks-hint to-err" role="alert">{{ localError ?? wt.error }}</p>
  </section>
</template>

<style scoped>
.to-row {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  gap: 6px;
  min-width: 0;
}
.to-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
}
.to-item {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 4px 6px;
  border-top: 1px solid var(--border-subtle);
}
.to-item.failed {
  background: color-mix(in srgb, var(--danger) 8%, transparent);
}
.to-step {
  min-width: 14px;
  color: var(--text-secondary);
  font-size: 11px;
}
.to-name {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-size: 12px;
}
.to-chip {
  font-size: 11px;
  padding: 0 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 3px;
  color: var(--text-secondary);
}
.to-chip[data-tone='attention'] {
  color: var(--danger);
  border-color: var(--danger);
}
.to-refs {
  font-family: var(--font-mono, monospace);
  overflow-wrap: anywhere;
}
.to-btn {
  padding: 2px 8px;
  border-radius: 4px;
  border: 1px solid var(--border-strong);
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}
.to-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
.to-link {
  background: none;
  border: none;
  padding: 0;
  color: var(--text-secondary);
  font-size: 11px;
  text-decoration: underline;
  cursor: pointer;
}
.to-input {
  flex: 1;
  min-width: 120px;
  padding: 2px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-input);
  color: var(--text-primary);
  font-size: 12px;
}
.to-err {
  color: var(--danger);
}
.to-btn:focus-visible,
.to-link:focus-visible,
.to-input:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
