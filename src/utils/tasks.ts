import type { TaskRunState, TaskState, TaskSummary, WorkspaceGroupRepo } from '../ipc/types';
import { repoForPath } from './repoScope';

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

/** List order, as in Rust: last update newest first, then id. */
export function compareSummaries(a: TaskSummary, b: TaskSummary): number {
  if (a.updatedMs !== b.updatedMs) return b.updatedMs - a.updatedMs;
  return a.id < b.id ? -1 : a.id > b.id ? 1 : 0;
}

/** Inserts or replaces a summary, keeping the list order. */
export function upsertSummary(list: TaskSummary[], t: TaskSummary): TaskSummary[] {
  const rest = list.filter((x) => x.id !== t.id);
  const i = rest.findIndex((x) => compareSummaries(t, x) < 0);
  return i === -1 ? [...rest, t] : [...rest.slice(0, i), t, ...rest.slice(i)];
}

/**
 * States a run can be started from (Rust re-checks): the run moves the task
 * to `running`. Backlog, completed, archived and stale tasks cannot run.
 */
export function canStartRun(state: TaskState): boolean {
  return !['backlog', 'completed', 'canceled', 'stale'].includes(state);
}

/** Sessions whose working folder is the repository or one of its worktrees. */
export function sessionsInRepo<T extends { workdir?: string | null }>(
  sessions: readonly T[],
  repos: readonly WorkspaceGroupRepo[],
  repoId: string,
): T[] {
  return sessions.filter((s) => repoForPath(repos, s.workdir)?.workspaceId === repoId);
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
