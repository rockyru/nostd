import type {
  DependencyOrder,
  OrchestrationRepo,
  OrchestrationRepoStatus,
  WorkspaceGroupRepo,
} from '../ipc/types';

/**
 * Plan layers for the selected repositories, taken from the workspace's full
 * dependency order so transitive dependencies through unselected repositories
 * still separate layers. Mirrors the Rust `create_orchestration`.
 */
export function planLayers(order: DependencyOrder, selected: string[]): string[][] {
  const pick = new Set(selected);
  return order.layers.map((l) => l.filter((id) => pick.has(id))).filter((l) => l.length > 0);
}

/** Display status: a running session with an open permission request is "waiting". */
export type WorkspaceTaskRepoState = OrchestrationRepoStatus | 'waiting';

export interface LayerSchedule {
  /** Pending repositories that may start now. */
  startable: string[];
  /** First layer with pending repositories that is held back, or null. */
  blockedLayer: number | null;
  /** Every repository is done or failed. */
  finished: boolean;
}

/**
 * Layer scheduling: layer n opens once every repository in layers < n is
 * `done`, or when the user released it ("continue anyway", `releasedLayer >= n`).
 * A failed repository keeps later layers closed until released.
 */
export function scheduleLayers(
  repos: Pick<OrchestrationRepo, 'repoId' | 'layer' | 'status'>[],
  releasedLayer: number,
): LayerSchedule {
  const layers = [...new Set(repos.map((r) => r.layer))].sort((a, b) => a - b);
  const startable: string[] = [];
  let blockedLayer: number | null = null;
  let earlierDone = true;
  for (const layer of layers) {
    const inLayer = repos.filter((r) => r.layer === layer);
    const open = earlierDone || layer <= releasedLayer;
    const pending = inLayer.filter((r) => r.status === 'pending').map((r) => r.repoId);
    if (open) startable.push(...pending);
    else if (pending.length > 0 && blockedLayer === null) blockedLayer = layer;
    earlierDone = earlierDone && inLayer.every((r) => r.status === 'done');
  }
  return {
    startable,
    blockedLayer,
    finished: repos.every((r) => r.status === 'done' || r.status === 'failed'),
  };
}

/**
 * Prompt for one repository: a preamble naming its repository, role,
 * dependencies and dependents (within the workspace), then the shared task.
 */
export function repoTaskPrompt(
  task: string,
  repo: Pick<WorkspaceGroupRepo, 'workspaceId' | 'name' | 'role' | 'dependsOn'>,
  allRepos: Pick<WorkspaceGroupRepo, 'workspaceId' | 'name' | 'dependsOn'>[],
  workspaceName: string,
): string {
  const nameOf = (id: string) => allRepos.find((r) => r.workspaceId === id)?.name ?? id;
  const deps = repo.dependsOn.map(nameOf);
  const dependents = allRepos
    .filter((r) => r.dependsOn.includes(repo.workspaceId))
    .map((r) => r.name);
  const list = (xs: string[]) => (xs.length ? xs.join(', ') : 'none');
  return [
    `You are one of several agents working on a shared task across the repositories of workspace "${workspaceName}".`,
    `Your repository: ${repo.name}${repo.role ? ` (role: ${repo.role})` : ''}. Only change files in this repository.`,
    `It depends on: ${list(deps)}. Repositories that depend on it: ${list(dependents)}.`,
    'Keep contracts used by dependents compatible, and say clearly in your final reply what changed in any shared API or type.',
    '',
    'Shared task:',
    task,
  ].join('\n');
}
