import { describe, expect, it } from 'vitest';
import { DEFAULT_AGENT_WORKFLOW_CONFIG, workflowPreset } from '../utils/agentWorkflow';
import { computeOrchestrationSnapshot, formatActivitySummary } from '../utils/orchestrationGraph';

describe('orchestrationGraph', () => {
  it('tracks Research, Implementation, and Validation stages dynamically from the active turn', () => {
    const runningEditSnap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 'r1', kind: 'tool', title: 'Read App.vue', status: 'completed', raw: { kind: 'read' } },
        {
          id: 'e1',
          kind: 'tool',
          title: 'Edit App.vue',
          status: 'in_progress',
          diffs: [{ path: 'src/App.vue', oldText: 'a', newText: 'b' }],
        },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Antigravity',
      isLoading: true,
      elapsedLabel: '01:34',
    });

    expect(runningEditSnap.modeLabel).toBe('Live workflow');
    expect(runningEditSnap.orchestratorEyebrow).toBe('ORCHESTRATOR');
    expect(runningEditSnap.orchestratorTitle).toBe('Antigravity');
    expect(runningEditSnap.subagentsCount).toBe(0);
    expect(runningEditSnap.completedCount).toBe(1);
    expect(runningEditSnap.executionTime).toBe('01:34');
    expect(runningEditSnap.stages.map((s) => `${s.title}:${s.status}`)).toEqual([
      'Research:completed',
      'Implementation:running',
      'Validation:queued',
    ]);
  });

  it('marks all 3 stages completed after research, edit, and test command succeed', () => {
    const doneSnap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 'r1', kind: 'tool', title: 'Read foo.rs', status: 'completed', raw: { kind: 'read' } },
        {
          id: 'e1',
          kind: 'tool',
          title: 'Edit foo.rs',
          status: 'completed',
          diffs: [{ path: 'src-tauri/src/foo.rs', oldText: 'x', newText: 'y' }],
        },
        { id: 'c1', kind: 'tool', title: 'cargo test', status: 'completed', raw: { kind: 'execute' } },
        { id: 'a1', kind: 'assistant', text: 'All tests pass.' },
      ],
      workflow: workflowPreset('performance'),
      providerLabel: 'Claude Code',
      isLoading: false,
      elapsedLabel: '00:42',
    });

    expect(doneSnap.completedCount).toBe(3);
    expect(doneSnap.stages.every((s) => s.status === 'completed')).toBe(true);
    expect(doneSnap.orchestratorSubtitle).toContain('Performance');
  });

  it('shows manual session mode when strategy is set to Manual', () => {
    const manualSnap = computeOrchestrationSnapshot({
      items: [],
      workflow: workflowPreset('manual'),
      providerLabel: 'Ollama',
      isLoading: false,
      elapsedLabel: '00:00',
    });

    expect(manualSnap.modeLabel).toBe('Manual mode');
    expect(manualSnap.orchestratorEyebrow).toBe('DIRECT SESSION');
    expect(manualSnap.subagentsCount).toBe(0);
    expect(manualSnap.completedCount).toBe(0);
  });

  it('counts only detected subagent dispatches', () => {
    const snap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 't1', kind: 'tool', title: 'Task: explore repo', status: 'completed', raw: { toolName: 'Task' } },
        { id: 't2', kind: 'tool', title: 'Task: find tests', status: 'completed', raw: { toolName: 'Task' } },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Claude Code',
      isLoading: false,
      elapsedLabel: '00:10',
    });
    expect(snap.subagentsCount).toBe(2);
    expect(snap.subagents.map((a) => `${a.title}:${a.status}`)).toEqual([
      'Task: explore repo:completed',
      'Task: find tests:completed',
    ]);
  });

  it('does not mark Validation for non-test commands', () => {
    const snap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 'c1', kind: 'tool', title: 'git status', status: 'completed', raw: { kind: 'execute' } },
        { id: 'c2', kind: 'tool', title: 'Run command', status: 'completed', raw: { kind: 'execute', rawInput: { command: 'ls -la' } } },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Claude Code',
      isLoading: false,
      elapsedLabel: '00:05',
    });
    expect(snap.stages.find((s) => s.id === 'validation')?.status).toBe('queued');
  });

  it('marks Validation running for a test command found in raw input', () => {
    const snap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 'c1', kind: 'tool', title: 'Bash', status: 'in_progress', raw: { kind: 'execute', rawInput: { command: 'pnpm vitest run' } } },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Claude Code',
      isLoading: true,
      elapsedLabel: '00:05',
    });
    expect(snap.stages.find((s) => s.id === 'validation')?.status).toBe('running');
  });

  it('reports stage activity counts and formats the summary', () => {
    const snap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 'r1', kind: 'tool', title: 'Read a.ts', status: 'completed', raw: { kind: 'read' } },
        { id: 'c1', kind: 'tool', title: 'pnpm test', status: 'in_progress', raw: { kind: 'execute' } },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Claude Code',
      isLoading: true,
      elapsedLabel: '00:07',
    });
    expect(snap.activity).toEqual({ running: 1, completed: 1, queued: 1, active: true });
    expect(formatActivitySummary(snap.activity)).toBe('1 running · 1 completed · 1 queued');
    expect(formatActivitySummary({ running: 0, completed: 0, queued: 0, active: false })).toBe('Idle');
  });

  it('marks failed subagent dispatches', () => {
    const snap = computeOrchestrationSnapshot({
      items: [
        { id: 'u1', kind: 'user' },
        { id: 't1', kind: 'tool', title: 'Agent: refactor', status: 'failed', raw: { toolName: 'Agent' } },
      ],
      workflow: DEFAULT_AGENT_WORKFLOW_CONFIG,
      providerLabel: 'Claude Code',
      isLoading: false,
      elapsedLabel: '00:03',
    });
    expect(snap.subagents[0]).toMatchObject({ status: 'failed', statusLabel: 'Failed' });
  });
});
