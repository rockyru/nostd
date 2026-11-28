import type { WorkspaceGroup } from '../ipc/types';
import { repoForPath } from './repoScope';

/** Where one agent session runs, resolved for display in the session list. */
export interface SessionLocation {
  /** Stable group key: `ws:<groupId>`, `dir:<folder path>`, or `other`. */
  groupKey: string;
  /** Group header: workspace name or folder name. */
  groupLabel: string;
  /** Full path or workspace description for the header tooltip. */
  groupTitle: string;
  kind: 'workspace' | 'folder' | 'other';
  /** Repository name inside a multi-repository workspace, else null. */
  repoName: string | null;
  /** Worktree folder name when the session runs in an isolated worktree. */
  worktreeName: string | null;
}

export interface SessionGroup<T> {
  key: string;
  label: string;
  title: string;
  kind: SessionLocation['kind'];
  items: { session: T; location: SessionLocation }[];
}

function basename(path: string): string {
  return path.split(/[\\/]/).filter(Boolean).pop() ?? path;
}

/**
 * A session worktree lives next to its repository as `<repo>-wt-<branch>`
 * (see `git_worktree_create`). Returns the repository path, or the input.
 */
export function originFolderOf(workdir: string): { folder: string; worktree: string | null } {
  const name = basename(workdir);
  const idx = name.indexOf('-wt-');
  if (idx <= 0) return { folder: workdir, worktree: null };
  const parent = workdir.slice(0, workdir.length - name.length).replace(/[\\/]+$/, '');
  const sep = workdir.includes('\\') && !workdir.includes('/') ? '\\' : '/';
  return { folder: `${parent}${sep}${name.slice(0, idx)}`, worktree: name };
}

/**
 * Resolves the workspace or folder a session belongs to. Workspaces are
 * matched by repository path (the active workspace first); anything else is
 * grouped by its folder, with isolated worktrees folded into their repository.
 */
export function resolveSessionLocation(
  workdir: string | null | undefined,
  groups: readonly WorkspaceGroup[],
  activeGroupId: string | null,
): SessionLocation {
  if (!workdir) {
    return {
      groupKey: 'other',
      groupLabel: 'Other',
      groupTitle: 'Folder unknown',
      kind: 'other',
      repoName: null,
      worktreeName: null,
    };
  }
  const { folder, worktree } = originFolderOf(workdir);
  const ordered = [...groups].sort(
    (a, b) => Number(b.id === activeGroupId) - Number(a.id === activeGroupId),
  );
  for (const g of ordered) {
    const repo = repoForPath(g.repos, workdir);
    if (repo) {
      return {
        groupKey: `ws:${g.id}`,
        groupLabel: g.name,
        groupTitle: `Workspace · ${g.repos.map((r) => r.name).join(', ')}`,
        kind: 'workspace',
        repoName: g.repos.length > 1 ? repo.name : null,
        worktreeName: worktree,
      };
    }
  }
  return {
    groupKey: `dir:${folder}`,
    groupLabel: basename(folder),
    groupTitle: folder,
    kind: 'folder',
    repoName: null,
    worktreeName: worktree,
  };
}

/** Groups sessions by location, keeping first-seen order for groups and sessions. */
export function groupSessionsByLocation<T extends { workdir?: string }>(
  sessions: readonly T[],
  groups: readonly WorkspaceGroup[],
  activeGroupId: string | null,
): SessionGroup<T>[] {
  const out = new Map<string, SessionGroup<T>>();
  for (const session of sessions) {
    const location = resolveSessionLocation(session.workdir, groups, activeGroupId);
    let group = out.get(location.groupKey);
    if (!group) {
      group = {
        key: location.groupKey,
        label: location.groupLabel,
        title: location.groupTitle,
        kind: location.kind,
        items: [],
      };
      out.set(location.groupKey, group);
    }
    group.items.push({ session, location });
  }
  return [...out.values()];
}
