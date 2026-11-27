import { describe, expect, it } from 'vitest';
import { changeChip } from '../utils/gitStatus';

const entry = (indexStatus: string, worktreeStatus: string, untracked = false) => ({
  indexStatus,
  worktreeStatus,
  untracked,
});

describe('changeChip', () => {
  it('maps porcelain codes to one chip kind and letter', () => {
    expect(changeChip(entry(' ', 'M'))).toMatchObject({ kind: 'modified', letter: 'M' });
    expect(changeChip(entry('M', 'M'))).toMatchObject({ kind: 'modified', letter: 'M' });
    expect(changeChip(entry('A', ' '))).toMatchObject({ kind: 'added', letter: 'A' });
    expect(changeChip(entry('A', 'M'))).toMatchObject({ kind: 'added', letter: 'A' });
    expect(changeChip(entry(' ', 'D'))).toMatchObject({ kind: 'deleted', letter: 'D' });
    expect(changeChip(entry('R', ' '))).toMatchObject({ kind: 'renamed', letter: 'R' });
    expect(changeChip(entry('?', '?', true))).toMatchObject({ kind: 'untracked', letter: 'U' });
  });

  it('flags merge conflicts', () => {
    for (const [x, y] of [['U', 'U'], ['A', 'A'], ['D', 'D'], ['U', 'D'], ['D', 'U']]) {
      expect(changeChip(entry(x, y)).kind).toBe('conflict');
    }
  });

  it('keeps the raw code in the tooltip', () => {
    expect(changeChip(entry(' ', 'M')).title).toBe('Modified (·M)');
  });
});
