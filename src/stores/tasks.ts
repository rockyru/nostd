import { defineStore } from 'pinia';
import { ref, shallowRef } from 'vue';
import {
  archiveTask,
  createTask,
  finishTaskRun,
  formatIpcError,
  getTask,
  listTasks,
  setTaskDependencies,
  linkTaskPlan,
  setTaskRequirements,
  setTaskSpec,
  setTaskWorkflowMode,
  startTaskRun,
  transitionTask,
} from '../ipc/client';
import type {
  AppErrorPayload,
  TaskDetail,
  TaskRunFinishInput,
  TaskState,
  TaskSummary,
  WorkflowMode,
} from '../ipc/types';
import { toSummary, upsertSummary } from '../utils/tasks';
import { gatesErrorText, isGatesUnmet } from '../utils/workflow';
import { useWorkspaceStore } from './workspace';

const PAGE = 100;

function isConflict(err: unknown): boolean {
  return typeof err === 'object' && err !== null && (err as Partial<AppErrorPayload>).code === 'CONFLICT';
}

/**
 * Persistent tasks of the current workspace (SC-02). The list holds
 * summaries only; one task's detail (description, runs, dependencies) is
 * loaded on demand and kept shallow.
 */
export const useTasksStore = defineStore('tasks', () => {
  const tasks = ref<TaskSummary[]>([]);
  const total = ref(0);
  const nextOffset = ref<number | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const detail = shallowRef<TaskDetail | null>(null);
  /** Workspace the list was loaded for. */
  const workspaceId = ref<string | null>(null);

  function currentWorkspace(): string | null {
    return useWorkspaceStore().activeGroupId;
  }

  async function load(): Promise<void> {
    const ws = currentWorkspace();
    if (ws !== workspaceId.value) detail.value = null;
    workspaceId.value = ws;
    if (!ws) {
      tasks.value = [];
      total.value = 0;
      nextOffset.value = null;
      return;
    }
    loading.value = true;
    try {
      const page = await listTasks(ws, null, PAGE, 0);
      if (workspaceId.value !== ws) return;
      tasks.value = page.tasks;
      total.value = page.total;
      nextOffset.value = page.nextOffset;
      error.value = null;
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      loading.value = false;
    }
  }

  async function loadMore(): Promise<void> {
    const ws = workspaceId.value;
    const offset = nextOffset.value;
    if (!ws || offset === null || loading.value) return;
    loading.value = true;
    try {
      const page = await listTasks(ws, null, PAGE, offset);
      if (workspaceId.value !== ws) return;
      const seen = new Set(tasks.value.map((t) => t.id));
      tasks.value = [...tasks.value, ...page.tasks.filter((t) => !seen.has(t.id))];
      total.value = page.total;
      nextOffset.value = page.nextOffset;
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      loading.value = false;
    }
  }

  function put(d: TaskDetail): void {
    if (d.workspaceId !== workspaceId.value) return;
    const isNew = !tasks.value.some((t) => t.id === d.id);
    tasks.value = upsertSummary(tasks.value, toSummary(d));
    if (isNew) total.value += 1;
    if (detail.value?.id === d.id) detail.value = d;
  }

  async function select(taskId: string): Promise<void> {
    const ws = workspaceId.value;
    if (!ws) return;
    try {
      const d = await getTask(ws, taskId);
      detail.value = d;
      tasks.value = upsertSummary(tasks.value, toSummary(d));
      error.value = null;
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  function clearSelection(): void {
    detail.value = null;
  }

  /**
   * Runs a mutation of the selected task with its current revision. A stale
   * revision (someone else changed it) reloads the task instead of retrying.
   */
  async function mutate(op: (ws: string, d: TaskDetail) => Promise<TaskDetail>): Promise<boolean> {
    const ws = workspaceId.value;
    const d = detail.value;
    if (!ws || !d) return false;
    try {
      put(await op(ws, d));
      error.value = null;
      return true;
    } catch (err) {
      if (isConflict(err)) {
        await select(d.id);
        error.value = 'This task changed since it was loaded; it has been reloaded.';
      } else if (isGatesUnmet(err)) {
        error.value = gatesErrorText(err);
      } else {
        error.value = formatIpcError(err);
      }
      return false;
    }
  }

  async function create(
    title: string,
    description: string,
    repoIds: string[],
    primaryRepoId: string | null,
  ): Promise<TaskDetail | null> {
    const ws = workspaceId.value ?? currentWorkspace();
    if (!ws) return null;
    try {
      const d = await createTask(
        { workspaceId: ws, repoIds, primaryRepoId: primaryRepoId ?? repoIds[0] ?? null },
        title,
        description,
      );
      workspaceId.value = ws;
      detail.value = null;
      put(d);
      error.value = null;
      return d;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  const transition = (to: TaskState) =>
    mutate((ws, d) => transitionTask(ws, d.id, d.revision, to));
  const archive = () => mutate((ws, d) => archiveTask(ws, d.id, d.revision));
  const setDependencies = (ids: string[]) =>
    mutate((ws, d) => setTaskDependencies(ws, d.id, d.revision, ids));
  const setSpec = (specId: string | null) => mutate((ws, d) => setTaskSpec(ws, d.id, d.revision, specId));
  const setRequirements = (keys: string[]) =>
    mutate((ws, d) => setTaskRequirements(ws, d.id, d.revision, keys));
  const setWorkflowMode = (mode: WorkflowMode) =>
    mutate((ws, d) => setTaskWorkflowMode(ws, d.id, mode, d.revision));
  const linkPlan = (planId: string | null) => mutate((ws, d) => linkTaskPlan(ws, d.id, d.revision, planId));
  const startRun =(repoId: string, sessionId: string | null = null) =>
    mutate((ws, d) =>
      startTaskRun({ workspaceId: ws, taskId: d.id, expectedRevision: d.revision, repoId, sessionId }),
    );
  const finishRun = (runId: string, state: TaskRunFinishInput['state']) =>
    mutate((ws, d) =>
      finishTaskRun({ workspaceId: ws, taskId: d.id, runId, expectedRevision: d.revision, state }),
    );

  /** SC-16: Ops asks the Agents sidebar to show a task or a spec. */
  const agentsFocus = ref<{ view: 'tasks' | 'specs'; id: string; seq: number } | null>(null);
  function focusInAgents(view: 'tasks' | 'specs', id: string): void {
    agentsFocus.value = { view, id, seq: (agentsFocus.value?.seq ?? 0) + 1 };
  }

  return {
    agentsFocus,
    focusInAgents,
    tasks,
    total,
    nextOffset,
    loading,
    error,
    detail,
    workspaceId,
    load,
    loadMore,
    select,
    clearSelection,
    put,
    create,
    transition,
    archive,
    setDependencies,
    setSpec,
    setRequirements,
    setWorkflowMode,
    linkPlan,
    startRun,
    finishRun,
  };
});
