import { describe, expect, it } from 'vitest';
import { summarizeExecutionTimeline, type ExecutionTimelineItem } from '../utils/executionTimeline';

describe('executionTimeline', () => {
  it('consolidates interleaved thoughts and plain tool steps into clean phase rows with token & file metrics', () => {
    const items: ExecutionTimelineItem[] = [
      {
        id: 't1',
        kind: 'thought',
        text: 'Let me inspect the agent protocol and manager first to trace ACP events.',
      },
      {
        id: 'tool1',
        kind: 'tool',
        title: 'Read protocol.rs',
        status: 'completed',
        raw: { kind: 'read', rawInput: { file_path: '/repo/src-tauri/src/agents/protocol.rs' } },
      },
      {
        id: 't2',
        kind: 'thought',
        text: 'Now check manager.rs and claude_cli.rs.',
      },
      {
        id: 'tool2',
        kind: 'tool',
        title: 'Read manager.rs',
        status: 'completed',
        raw: { kind: 'read', rawInput: { file_path: '/repo/src-tauri/src/agents/manager.rs' } },
      },
      {
        id: 'tool3',
        kind: 'tool',
        title: 'Read protocol.rs',
        status: 'completed',
        raw: { kind: 'read', rawInput: { file_path: '/repo/src-tauri/src/agents/protocol.rs' } },
      },
      {
        id: 'tool4',
        kind: 'tool',
        title: 'Read commands',
        status: 'in_progress',
        raw: { kind: 'read', rawInput: { file_path: '/repo/src-tauri/src/commands/mod.rs' } },
      },
    ];

    const summary = summarizeExecutionTimeline(items, {
      workspaceRoot: '/repo',
      isLive: true,
    });

    expect(summary.status).toBe('run');
    expect(summary.headline).toBe('Analyzing project');
    // protocol.rs read twice counts as 1 unique file; total unique files = 3
    expect(summary.uniqueFilesCount).toBe(3);
    expect(summary.thoughtCount).toBe(2);
    expect(summary.toolCount).toBe(4);
    expect(summary.approxTokens).toBeGreaterThan(0);
    expect(summary.metricsLabel).toContain('3 unique files inspected');
    expect(summary.metricsLabel).toContain('tokens');

    expect(summary.phases).toHaveLength(2);
    expect(summary.phases[0]).toMatchObject({
      label: 'Inspect agent architecture',
      detail: 'protocol.rs, manager.rs',
      status: 'ok',
    });
    expect(summary.phases[1]).toMatchObject({
      label: 'Reviewing IPC command handlers',
      detail: 'src-tauri/src/commands/mod.rs',
      status: 'run',
    });
  });

  it('tracks completed, command, subagent, and error summaries', () => {
    const items: ExecutionTimelineItem[] = [
      {
        id: 'sub1',
        kind: 'tool',
        title: 'invoke_subagent',
        status: 'completed',
        raw: { toolName: 'invoke_subagent', rawInput: { description: 'Audit provider config' } },
      },
      {
        id: 'cmd1',
        kind: 'tool',
        title: 'Run pnpm test',
        status: 'failed',
        raw: { kind: 'execute', rawInput: { command: 'pnpm test' } },
      },
    ];

    const summary = summarizeExecutionTimeline(items, { isLive: false });
    expect(summary.status).toBe('fail');
    expect(summary.headline).toBe('Execution encountered an error');
    expect(summary.subagentCount).toBe(1);
    expect(summary.commandCount).toBe(1);
    expect(summary.metricsLabel).toContain('1 command');
    expect(summary.phases[0].label).toBe('Delegate subagent task');
    expect(summary.phases[1].status).toBe('fail');
  });

  it('bounds huge phase lists cleanly while keeping recent context visible', () => {
    const categories = ['read', 'search', 'execute'] as const;
    const items: ExecutionTimelineItem[] = Array.from({ length: 18 }, (_, i) => {
      const kind = categories[i % categories.length];
      return {
        id: `s-${i}`,
        kind: 'tool' as const,
        title: `${kind} step ${i}`,
        status: 'completed',
        raw:
          kind === 'read'
            ? { kind, rawInput: { file_path: `/repo/src/mod${i}.ts` } }
            : kind === 'search'
              ? { kind, rawInput: { query: `q${i}` } }
              : { kind, rawInput: { command: `echo ${i}` } },
      };
    });

    const summary = summarizeExecutionTimeline(items, { workspaceRoot: '/repo', isLive: false });
    expect(summary.phases.length).toBe(8);
    expect(summary.phases.some((p) => p.id === 'phase-collapsed')).toBe(true);
  });
});
