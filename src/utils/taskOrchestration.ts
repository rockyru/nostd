import type { Orchestration, OrchestrationRepoStatus, TaskDetail, TaskRunState } from '../ipc/types';
import { scheduleLayers } from './workspaceTask';

/** One repository of a task-linked workspace task, for the task detail (SC-12). */
export interface TaskOrchestrationRow {
  repoId: string;
  name: string;
  layer: number;
  /** The W8 row's own status. */
  status: OrchestrationRepoStatus;
  /** State of the linked task run, when there is one. */
  runState: TaskRunState | null;
  outOfScopeReason: string | null;
  /** Refs the repository's work is bound to: base ref, run base and head. */
  refs: string[];
  failed: boolean;
  canRetry: boolean;
  canMarkOutOfScope: boolean;
}

export interface TaskOrchestrationView {
  rows: TaskOrchestrationRow[];
  failed: TaskOrchestrationRow[];
  done: number;
  total: number;
  /** A layer is held back by a failure; "Continue" releases it. */
  blockedLayer: number | null;
  /** One line, e.g. "1 of 2 repositories failed: web". */
  summary: string;
}

const short = (sha: string) => sha.slice(0, 7);

/**
 * Per-repository status, failures, affected refs and the recovery actions
 * available (retry, mark out of scope, continue). Pure.
 */
export function taskOrchestrationView(
  task: Pick<TaskDetail, 'repos' | 'runs'>,
  o: Pick<Orchestration, 'repos' | 'releasedLayer'>,
  names: Record<string, string>,
): TaskOrchestrationView {
  const rows: TaskOrchestrationRow[] = o.repos.map((r) => {
    const repo = task.repos.find((x) => x.repoId === r.repoId);
    const run = r.taskRunId ? (task.runs.find((x) => x.id === r.taskRunId) ?? null) : null;
    const outOfScopeReason = repo?.outOfScopeReason ?? null;
    const refs: string[] = [];
    if (repo?.baseRef) refs.push(`base ${repo.baseRef}`);
    if (run?.checkpointBase) refs.push(`from ${short(run.checkpointBase)}`);
    if (run?.checkpointHead) refs.push(`head ${short(run.checkpointHead)}`);
    const failed = r.status === 'failed';
    return {
      repoId: r.repoId,
      name: names[r.repoId] ?? 'Removed repository',
      layer: r.layer,
      status: r.status,
      runState: run?.state ?? null,
      outOfScopeReason,
      refs,
      failed,
      canRetry: failed && !outOfScopeReason,
      canMarkOutOfScope: failed && !outOfScopeReason,
    };
  });
  const failed = rows.filter((r) => r.failed);
  const done = rows.filter((r) => r.status === 'done').length;
  const { blockedLayer } = scheduleLayers(o.repos, o.releasedLayer);
  let summary: string;
  if (failed.length) {
    summary = `${failed.length} of ${rows.length} ${rows.length === 1 ? 'repository' : 'repositories'} failed: ${failed
      .map((r) => r.name)
      .join(', ')}`;
  } else if (done === rows.length) {
    summary = `All ${rows.length} repositories done`;
  } else {
    summary = `${done} of ${rows.length} repositories done`;
  }
  return { rows, failed, done, total: rows.length, blockedLayer, summary };
}

/** The task text a workspace task sends to every repository session. */
export function taskOrchestrationText(task: Pick<TaskDetail, 'stableKey' | 'title' | 'description'>): string {
  const body = task.description.trim();
  return `${task.stableKey}: ${task.title}${body ? `\n\n${body}` : ''}`;
}

/** In-scope repositories of a task (not marked out of scope), in task order. */
export function inScopeRepoIds(task: Pick<TaskDetail, 'repos'>): string[] {
  return task.repos.filter((r) => !r.outOfScopeReason).map((r) => r.repoId);
}
