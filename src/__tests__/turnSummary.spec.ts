import { describe, expect, it } from 'vitest';
import {
  classifyToolStep,
  shortFilePath,
  summarizeDiffGroup,
  summarizeToolGroup,
} from '../utils/turnSummary';

describe('classifyToolStep', () => {
  it('prefers explicit ACP kind metadata', () => {
    expect(classifyToolStep({ id: '1', title: 'Step', raw: { kind: 'read' } })).toBe('read');
    expect(classifyToolStep({ id: '2', title: 'Step', raw: { update: { kind: 'search' } } })).toBe('search');
    expect(classifyToolStep({ id: '3', title: 'Step', raw: { kind: 'edit' } })).toBe('edit');
    expect(classifyToolStep({ id: '4', title: 'Step', raw: { kind: 'delete' } })).toBe('edit');
    expect(classifyToolStep({ id: '5', title: 'Step', raw: { kind: 'execute' } })).toBe('command');
  });

  it('classifies by title and falls back to rawInput shape', () => {
    expect(classifyToolStep({ id: '1', title: 'read_file' })).toBe('read');
    expect(classifyToolStep({ id: '2', title: 'grep_search' })).toBe('search');
    expect(classifyToolStep({ id: '3', title: 'Update(src/App.vue)' })).toBe('edit');
    expect(classifyToolStep({ id: '4', title: 'Bash' })).toBe('command');
    expect(
      classifyToolStep({ id: '5', title: 'Step', raw: { rawInput: { CommandLine: 'pnpm test' } } }),
    ).toBe('command');
    expect(
      classifyToolStep({ id: '6', title: 'Step', raw: { input: { pattern: 'foo' } } }),
    ).toBe('search');
    expect(
      classifyToolStep({ id: '7', title: 'Step', raw: { rawInput: { file_path: '/w/src/a.ts' } } }),
    ).toBe('read');
    expect(classifyToolStep({ id: '8', title: 'CustomMCP' })).toBe('other');
  });
});

describe('shortFilePath', () => {
  it('returns workspace-relative paths inside root and shortens deep outside paths', () => {
    expect(shortFilePath('/Users/dev/nostd-dev/src/App.vue', '/Users/dev/nostd-dev')).toBe(
      'src/App.vue',
    );
    expect(shortFilePath('/Users/dev/nostd-dev/src/App.vue', '/Users/dev/nostd-dev/')).toBe(
      'src/App.vue',
    );
    expect(shortFilePath('./src/utils/turnSummary.ts', '/Users/dev/nostd-dev')).toBe(
      'src/utils/turnSummary.ts',
    );
    expect(shortFilePath('/other/deep/nested/dir/file.ts', '/Users/dev/nostd-dev')).toBe(
      '…/nested/dir/file.ts',
    );
    expect(shortFilePath('/tmp/log.txt', '/Users/dev/nostd-dev')).toBe('/tmp/log.txt');
    expect(shortFilePath('')).toBe('');
  });
});

describe('summarizeToolGroup', () => {
  it('builds natural headlines, shortened target previews, and aggregate status', () => {
    const summary = summarizeToolGroup(
      [
        {
          id: 't1',
          title: 'read_file',
          status: 'completed',
          raw: { rawInput: { file_path: '/w/src/App.vue' } },
        },
        {
          id: 't2',
          title: 'read_file',
          status: 'completed',
          raw: { rawInput: { file_path: '/w/src/stores/workspace.ts' } },
        },
        {
          id: 't3',
          title: 'grep_search',
          status: 'completed',
          raw: { rawInput: { query: 'timelineBlocks' } },
        },
        {
          id: 't4',
          title: 'run_command',
          status: 'completed',
          raw: { rawInput: { CommandLine: 'pnpm typecheck' } },
        },
        {
          id: 't5',
          title: 'read_file',
          status: 'completed',
          raw: { rawInput: { file_path: '/w/src/main.ts' } },
        },
      ],
      '/w',
    );

    expect(summary.headline).toBe('Inspected 3 files · Searched 1 query · Ran 1 command');
    expect(summary.preview).toBe('src/App.vue · src/stores/workspace.ts · timelineBlocks +2');
    expect(summary.status).toBe('ok');
    expect(summary.total).toBe(5);
    expect(summary.counts).toEqual({ read: 3, search: 1, edit: 0, command: 1, other: 0 });
  });

  it('tracks running, pending, and failed states accurately', () => {
    expect(
      summarizeToolGroup([
        { id: '1', title: 'read_file', status: 'completed' },
        { id: '2', title: 'run_command', status: 'in_progress' },
      ]).status,
    ).toBe('running');

    expect(
      summarizeToolGroup([
        { id: '1', title: 'read_file', status: 'completed' },
        { id: '2', title: 'run_command', status: 'failed' },
      ]).status,
    ).toBe('fail');

    expect(
      summarizeToolGroup([
        { id: '1', title: 'CustomTool', status: 'pending' },
      ]),
    ).toMatchObject({
      headline: '1 action',
      status: 'pending',
    });
  });
});

describe('summarizeDiffGroup', () => {
  it('consolidates duplicate edits per unique file path, sums net stats, and preserves individual operations', () => {
    const group = summarizeDiffGroup(
      [
        {
          id: 'd1',
          status: 'completed',
          raw: { id: 'd1' },
          diffs: [
            { path: '/w/src/App.vue', oldText: 'a\nb\n', newText: 'a\nB\nc\n', isNewFile: false },
            { path: '/w/src/new.ts', oldText: '', newText: 'line1\nline2', isNewFile: true },
          ],
        },
        {
          id: 'd2',
          status: 'completed',
          raw: { id: 'd2' },
          diffs: [
            { path: '/w/src/App.vue', oldText: 'a\nB\nc\n', newText: 'a\nB\nc\nd\n', isNewFile: false },
          ],
        },
      ],
      '/w',
    );

    expect(group.fileCount).toBe(2);
    expect(group.entries).toHaveLength(2);
    expect(group.entries[0]).toMatchObject({
      key: 'file-src/App.vue',
      fileName: 'App.vue',
      dirPath: 'src/',
      displayPath: 'src/App.vue',
      openPath: 'src/App.vue',
      added: 3,
      removed: 1,
      editCount: 2,
    });
    expect(group.entries[0].operations).toHaveLength(2);
    expect(group.entries[1]).toMatchObject({
      key: 'file-src/new.ts',
      fileName: 'new.ts',
      dirPath: 'src/',
      displayPath: 'src/new.ts',
      added: 2,
      removed: 0,
      editCount: 1,
    });
    expect(group.totalAdded).toBe(5);
    expect(group.totalRemoved).toBe(1);
    expect(group.status).toBe('ok');

    // Second invocation exercises the cached stats lookup with identical results.
    const cached = summarizeDiffGroup(
      [
        {
          id: 'd1',
          status: 'completed',
          diffs: [
            { path: '/w/src/App.vue', oldText: 'a\nb\n', newText: 'a\nB\nc\n', isNewFile: false },
          ],
        },
      ],
      '/w',
    );
    expect(cached.entries[0].added).toBe(2);
    expect(cached.entries[0].removed).toBe(1);
  });
});
