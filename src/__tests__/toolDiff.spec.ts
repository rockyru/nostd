import { describe, expect, it } from 'vitest';
import {
  collapseContext,
  diffLines,
  diffStats,
  extractToolDiffs,
  findSnippetLine,
  toWorkspaceRelative,
} from '../utils/toolDiff';

describe('extractToolDiffs', () => {
  it('reads ACP diff content blocks', () => {
    const diffs = extractToolDiffs({
      sessionUpdate: 'tool_call',
      content: [
        { type: 'content', content: { type: 'text', text: 'x' } },
        { type: 'diff', path: '/w/a.ts', oldText: 'a', newText: 'b' },
        { type: 'diff', path: '/w/new.ts', oldText: null, newText: 'c' },
      ],
    });
    expect(diffs).toEqual([
      { path: '/w/a.ts', oldText: 'a', newText: 'b', isNewFile: false },
      { path: '/w/new.ts', oldText: '', newText: 'c', isNewFile: true },
    ]);
  });

  it('reads Claude Code Edit / MultiEdit / Write inputs', () => {
    expect(
      extractToolDiffs({ rawInput: { file_path: '/w/a.ts', old_string: 'x', new_string: 'y' } }),
    ).toEqual([{ path: '/w/a.ts', oldText: 'x', newText: 'y', isNewFile: false }]);
    expect(
      extractToolDiffs({
        rawInput: {
          file_path: '/w/a.ts',
          edits: [
            { old_string: '1', new_string: '2' },
            { old_string: '3', new_string: '4' },
          ],
        },
      }),
    ).toHaveLength(2);
    expect(extractToolDiffs({ rawInput: { file_path: '/w/b.md', content: 'hi\n' } })).toEqual([
      { path: '/w/b.md', oldText: '', newText: 'hi\n', isNewFile: true },
    ]);
  });

  it('ignores non-edit tools', () => {
    expect(extractToolDiffs({ rawInput: { command: 'ls' } })).toEqual([]);
    expect(extractToolDiffs({ rawInput: { file_path: '/w/a.ts' } })).toEqual([]);
    expect(extractToolDiffs(null)).toEqual([]);
  });
});

describe('diffLines', () => {
  it('marks added, removed and context lines', () => {
    const rows = diffLines('a\nb\nc\n', 'a\nB\nc\nd\n');
    expect(rows.map((r) => `${r.type}:${r.text}`)).toEqual([
      'ctx:a',
      'del:b',
      'add:B',
      'ctx:c',
      'add:d',
    ]);
    expect(diffStats(rows)).toEqual({ added: 2, removed: 1 });
    const add = rows.find((r) => r.text === 'd');
    expect(add).toMatchObject({ oldIdx: -1, newIdx: 3 });
  });

  it('treats a new file as all additions', () => {
    const rows = diffLines('', 'x\ny');
    expect(rows.every((r) => r.type === 'add')).toBe(true);
    expect(rows).toHaveLength(2);
  });
});

describe('collapseContext', () => {
  it('replaces long unchanged runs with a gap row', () => {
    const old = Array.from({ length: 20 }, (_, i) => `l${i}`).join('\n');
    const next = old.replace('l10', 'L10');
    const rows = collapseContext(diffLines(old, next), 2);
    expect(rows[0]).toMatchObject({ type: 'gap', text: '8 unchanged lines' });
    expect(rows.filter((r) => r.type === 'ctx')).toHaveLength(4);
    expect(rows[rows.length - 1]).toMatchObject({ type: 'gap', text: '7 unchanged lines' });
  });
});

describe('helpers', () => {
  it('finds the 1-based line of a snippet', () => {
    expect(findSnippetLine('a\nb\nc', 'b\nc')).toBe(2);
    expect(findSnippetLine('a\nb', 'zz')).toBeNull();
  });

  it('maps absolute paths into the workspace', () => {
    expect(toWorkspaceRelative('/w/src/a.ts', '/w')).toBe('src/a.ts');
    expect(toWorkspaceRelative('/other/a.ts', '/w')).toBeNull();
    expect(toWorkspaceRelative('src/a.ts', '/w')).toBe('src/a.ts');
  });
});
