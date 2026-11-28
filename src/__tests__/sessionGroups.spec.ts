import { describe, expect, it } from 'vitest';
import type { WorkspaceGroup } from '../ipc/types';
import {
  groupSessionsByLocation,
  originFolderOf,
  resolveSessionLocation,
} from '../utils/sessionGroups';

const repo = (id: string, name: string, canonicalPath: string) =>
  ({ id, name, canonicalPath }) as unknown as WorkspaceGroup['repos'][number];

const groups: WorkspaceGroup[] = [
  {
    id: 'g-pulse',
    name: 'Pulse',
    activeRepoId: null,
    lastOpenedMs: 0,
    repos: [repo('r1', 'pulse-api', '/dev/pulse-api'), repo('r2', 'pulse-web', '/dev/pulse-web')],
  },
  {
    id: 'g-solo',
    name: 'Solo',
    activeRepoId: null,
    lastOpenedMs: 0,
    repos: [repo('r3', 'nostd', '/dev/nostd')],
  },
];

describe('session locations', () => {
  it('maps a session worktree back to its repository folder', () => {
    expect(originFolderOf('/dev/nostd-wt-nostd-agent-ab12')).toEqual({
      folder: '/dev/nostd',
      worktree: 'nostd-wt-nostd-agent-ab12',
    });
    expect(originFolderOf('/dev/247-fleet')).toEqual({ folder: '/dev/247-fleet', worktree: null });
  });

  it('labels workspace sessions with the workspace and, for several repos, the repo', () => {
    const loc = resolveSessionLocation('/dev/pulse-web/src', groups, null);
    expect(loc).toMatchObject({ groupKey: 'ws:g-pulse', groupLabel: 'Pulse', repoName: 'pulse-web' });
    const solo = resolveSessionLocation('/dev/nostd', groups, null);
    expect(solo).toMatchObject({ groupKey: 'ws:g-solo', groupLabel: 'Solo', repoName: null });
  });

  it('keeps isolated worktree sessions in their workspace and names the worktree', () => {
    const loc = resolveSessionLocation('/dev/pulse-api-wt-nostd-agent-1', groups, null);
    expect(loc).toMatchObject({
      groupKey: 'ws:g-pulse',
      repoName: 'pulse-api',
      worktreeName: 'pulse-api-wt-nostd-agent-1',
    });
  });

  it('prefers the active workspace when a repo is in several workspaces', () => {
    const both: WorkspaceGroup[] = [
      ...groups,
      { id: 'g-other', name: 'Other WS', activeRepoId: null, lastOpenedMs: 0, repos: [repo('r9', 'nostd', '/dev/nostd')] },
    ];
    expect(resolveSessionLocation('/dev/nostd', both, 'g-other').groupKey).toBe('ws:g-other');
  });

  it('groups single folders by folder name, folding their worktrees in', () => {
    const a = resolveSessionLocation('/work/247-fleet', groups, null);
    const b = resolveSessionLocation('/work/247-fleet-wt-nostd-agent-9', groups, null);
    expect(a).toMatchObject({ groupKey: 'dir:/work/247-fleet', groupLabel: '247-fleet', kind: 'folder' });
    expect(b.groupKey).toBe(a.groupKey);
    expect(b.worktreeName).toBe('247-fleet-wt-nostd-agent-9');
  });

  it('puts sessions without a folder under "Other"', () => {
    expect(resolveSessionLocation(undefined, groups, null)).toMatchObject({ groupKey: 'other', groupLabel: 'Other' });
  });

  it('groups sessions in first-seen order', () => {
    const sessions = [
      { id: '1', workdir: '/work/247-fleet' },
      { id: '2', workdir: '/dev/pulse-api' },
      { id: '3', workdir: '/work/247-fleet' },
      { id: '4' },
    ];
    const out = groupSessionsByLocation(sessions, groups, null);
    expect(out.map((g) => [g.label, g.items.map((i) => i.session.id)])).toEqual([
      ['247-fleet', ['1', '3']],
      ['Pulse', ['2']],
      ['Other', ['4']],
    ]);
  });
});
