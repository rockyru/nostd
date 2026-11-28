import type { TaskRunState, TaskState, TaskSummary } from '../ipc/types';

/** Text label for every task state (state chips never rely on colour alone). */
export const TASK_STATE_LABEL: Record<TaskState, string> = {
  backlog: 'Backlog',
  ready: 'Ready',
  running: 'Running',
  awaiting_input: 'Needs input',
  awaiting_approval: 'Needs approval',
  blocked: 'Blocked',
  validating: 'Validating',
  reviewing: 'Reviewing',
  completed: 'Completed',
  failed: 'Failed',
  canceled: 'Archived',
  stale: 'Stale',
};

export const TASK_RUN_STATE_LABEL: Record<TaskRunState, string> = {
  queued: 'Queued',
  running: 'Running',
  paused: 'Paused',
  awaiting_input: 'Needs input',
  awaiting_approval: 'Needs approval',
  failed: 'Failed',
  canceled: 'Canceled',
  completed: 'Completed',
  interrupted: 'Interrupted',
};

/** Verb shown on the button that moves a task to `to`. */
export function transitionActionLabel(to: TaskState): string {
  switch (to) {
    case 'backlog':
      return 'Move to backlog';
    case 'ready':
      return 'Mark ready';
    case 'running':
      return 'Start';
    case 'canceled':
      return 'Archive';
    default:
      return TASK_STATE_LABEL[to];
  }
}

/** Visual tone of a state chip (paired with its text label). */
export type TaskTone = 'neutral' | 'active' | 'attention' | 'done' | 'danger';

export function taskStateTone(state: TaskState): TaskTone {
  switch (state) {
    case 'running':
    case 'validating':
    case 'reviewing':
      return 'active';
    case 'awaiting_input':
    case 'awaiting_approval':
    case 'blocked':
    case 'stale':
      return 'attention';
    case 'completed':
      return 'done';
    case 'failed':
      return 'danger';
    default:
      return 'neutral';
  }
}

export function isActiveRunState(state: TaskRunState): boolean {
  return (
    state === 'queued' ||
    state === 'running' ||
    state === 'paused' ||
    state === 'awaiting_input' ||
    state === 'awaiting_approval'
  );
}

/** Repository names of a task's scope; ids no longer in the workspace show as removed. */
export function taskRepoNames(
  repoIds: string[],
  repos: { workspaceId: string; name: string }[],
): string[] {
  return repoIds.map((id) => repos.find((r) => r.workspaceId === id)?.name ?? 'removed repository');
}

/** Inserts or replaces a summary, keeping the list ordered by last update (newest first). */
export function upsertSummary(list: TaskSummary[], t: TaskSummary): TaskSummary[] {
  const rest = list.filter((x) => x.id !== t.id);
  const i = rest.findIndex((x) => x.updatedMs <= t.updatedMs);
  return i === -1 ? [...rest, t] : [...rest.slice(0, i), t, ...rest.slice(i)];
}

/** Strips a detail down to the list fields so large text stays out of the list. */
export function toSummary<T extends TaskSummary>(t: T): TaskSummary {
  return {
    id: t.id,
    workspaceId: t.workspaceId,
    stableKey: t.stableKey,
    title: t.title,
    state: t.state,
    stateReason: t.stateReason,
    workflowMode: t.workflowMode,
    primaryRepoId: t.primaryRepoId,
    repoIds: t.repoIds,
    revision: t.revision,
    updatedMs: t.updatedMs,
  };
}
