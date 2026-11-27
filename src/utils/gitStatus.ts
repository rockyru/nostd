export type ChangeKind = 'modified' | 'added' | 'deleted' | 'renamed' | 'untracked' | 'conflict';

const CHANGE_LABEL: Record<ChangeKind, string> = {
  modified: 'Modified',
  added: 'Added',
  deleted: 'Deleted',
  renamed: 'Renamed',
  untracked: 'Untracked',
  conflict: 'Conflict',
};

/** Collapse git's two-letter porcelain status into one chip. */
export function changeChip(entry: { indexStatus: string; worktreeStatus: string; untracked: boolean }): {
  kind: ChangeKind;
  letter: string;
  title: string;
} {
  const x = entry.indexStatus.trim();
  const y = entry.worktreeStatus.trim();
  const raw = `${entry.indexStatus}${entry.worktreeStatus}`;
  let kind: ChangeKind;
  if (entry.untracked || raw === '??') kind = 'untracked';
  else if (x === 'U' || y === 'U' || raw === 'AA' || raw === 'DD') kind = 'conflict';
  else if (x === 'D' || y === 'D') kind = 'deleted';
  else if (x === 'R' || x === 'C') kind = 'renamed';
  else if (x === 'A') kind = 'added';
  else kind = 'modified';
  const letter = kind === 'untracked' ? 'U' : kind === 'conflict' ? '!' : kind[0].toUpperCase();
  return { kind, letter, title: `${CHANGE_LABEL[kind]} (${raw.replace(/ /g, '·')})` };
}

/** Why an agent worktree cannot be removed, or `null` when it can. */
export function worktreeRemovalBlocker(wt: {
  isMain: boolean;
  isAgent: boolean;
  inUse: boolean;
  isDirty: boolean;
}): string | null {
  if (wt.isMain) return 'The main checkout cannot be removed';
  if (!wt.isAgent) return 'Only agent worktrees can be removed here';
  if (wt.inUse) return 'In use by a running agent session';
  if (wt.isDirty) return 'Has uncommitted changes';
  return null;
}
