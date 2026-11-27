import type { WorkspaceGroupRepo } from '../ipc/types';

/**
 * The workspace repository a directory belongs to: the repository folder
 * itself, anything inside it, or one of its sibling agent worktrees
 * (`<repo>-wt-<branch>`, see `git_worktree_create`).
 */
export function repoForPath(
  repos: readonly WorkspaceGroupRepo[],
  dir: string | null | undefined,
): WorkspaceGroupRepo | null {
  if (!dir) return null;
  let best: WorkspaceGroupRepo | null = null;
  for (const r of repos) {
    const root = r.canonicalPath;
    const hit =
      dir === root || dir.startsWith(`${root}/`) || dir.startsWith(`${root}-wt-`);
    // Prefer the longest root so nested repositories resolve to the inner one.
    if (hit && (!best || root.length > best.canonicalPath.length)) best = r;
  }
  return best;
}
