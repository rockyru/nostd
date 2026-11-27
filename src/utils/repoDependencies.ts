import type { DependencyOrder, WorkspaceGroupRepo } from '../ipc/types';

type Node = Pick<WorkspaceGroupRepo, 'workspaceId' | 'dependsOn'>;

/**
 * Dependencies-first layers, stable by position. Mirrors the Rust
 * `dependency_order`; returns null on a cycle. Unknown ids are ignored.
 */
export function dependencyOrder(repos: Node[]): DependencyOrder | null {
  const ids = new Set(repos.map((r) => r.workspaceId));
  const placed = new Set<string>();
  const layers: string[][] = [];
  while (placed.size < repos.length) {
    const layer = repos
      .filter(
        (r) =>
          !placed.has(r.workspaceId) &&
          r.dependsOn.every((d) => !ids.has(d) || placed.has(d)),
      )
      .map((r) => r.workspaceId);
    if (layer.length === 0) return null;
    layer.forEach((id) => placed.add(id));
    layers.push(layer);
  }
  return { order: layers.flat(), layers };
}

/** True when `repoId` depending on `candidateId` would close a cycle (or is itself). */
export function wouldCreateCycle(repos: Node[], repoId: string, candidateId: string): boolean {
  if (repoId === candidateId) return true;
  const next = repos.map((r) =>
    r.workspaceId === repoId && !r.dependsOn.includes(candidateId)
      ? { ...r, dependsOn: [...r.dependsOn, candidateId] }
      : r,
  );
  return dependencyOrder(next) === null;
}
