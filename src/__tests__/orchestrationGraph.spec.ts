import { describe, expect, it } from 'vitest';
import { DEFAULT_AGENT_WORKFLOW_CONFIG, workflowPreset } from '../utils/agentWorkflow';
import { computeOrchestrationSnapshot } from '../utils/orchestrationGraph';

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
    expect(runningEditSnap.subagentsCount).toBe(3);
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
});
