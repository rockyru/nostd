import { describe, expect, it } from 'vitest';
import { workflowPreset } from '../utils/agentWorkflow';
import {
  composerExecutionStatus,
  effortOptionsFor,
  executionChanges,
  hasExecutionChanges,
  nextWorkflowConfig,
  permissionModeMeta,
  selectedStrategyId,
  type ExecutionDraft,
} from '../utils/composerControls';

const base: ExecutionDraft = {
  profileId: 'default',
  strategy: 'balanced',
  effort: 'default',
  subagentHints: true,
  autoFix: null,
  autoFixRounds: null,
};

describe('composerExecutionStatus', () => {
  it('prefers approval, then running, then errors', () => {
    expect(composerExecutionStatus({ loading: true, hasPendingApproval: true, queuedCount: 0 }).label).toBe(
      'Awaiting approval',
    );
    expect(composerExecutionStatus({ loading: true, statusLabel: 'Editing', queuedCount: 0 })).toEqual({
      visible: true,
      tone: 'run',
      label: 'Editing',
    });
    expect(composerExecutionStatus({ loading: false, sessionState: 'failed', queuedCount: 0 }).tone).toBe('danger');
  });

  it('is hidden when idle with nothing queued, shown as Ready with a queue', () => {
    expect(composerExecutionStatus({ loading: false, queuedCount: 0 }).visible).toBe(false);
    expect(composerExecutionStatus({ loading: false, queuedCount: 2 })).toMatchObject({ visible: true, label: 'Ready' });
  });
});

describe('permissionModeMeta', () => {
  it('calls auto mode Auto-approve and marks it elevated', () => {
    expect(permissionModeMeta('auto')).toMatchObject({ label: 'Auto-approve', elevated: true });
    expect(permissionModeMeta('ask')).toMatchObject({ label: 'Ask for approval', elevated: false });
  });
});

describe('effortOptionsFor', () => {
  it('lists Claude efforts and says Auto when effort adapts', () => {
    const opts = effortOptionsFor('claude-terminal', undefined, true);
    expect(opts.map((o) => o.value)).toEqual(['default', 'low', 'medium', 'high', 'xhigh', 'max']);
    expect(opts[0].label).toMatch(/^Auto/);
    expect(effortOptionsFor('claude-terminal', undefined, false)[0].label).toBe('Default');
  });

  it("uses the Codex model's efforts and hides the control otherwise", () => {
    expect(effortOptionsFor('codex', ['low', 'high'], false).map((o) => o.value)).toEqual(['default', 'low', 'high']);
    expect(effortOptionsFor('codex', [], false)).toEqual([]);
    expect(effortOptionsFor('local', undefined, false)).toEqual([]);
  });
});

describe('nextWorkflowConfig', () => {
  it('is null when nothing changed', () => {
    expect(nextWorkflowConfig(workflowPreset('balanced'), { strategy: 'balanced', subagentHints: true })).toBeNull();
  });

  it('applies the picked preset', () => {
    expect(nextWorkflowConfig(workflowPreset('balanced'), { strategy: 'economy', subagentHints: null })).toEqual(
      workflowPreset('economy'),
    );
  });

  it('keeps a Custom config from Settings when no strategy is picked', () => {
    const custom = { ...workflowPreset('custom'), httpMaxHistoryMessages: 7 };
    expect(nextWorkflowConfig(custom, { strategy: 'custom', subagentHints: true })).toBeNull();
    const off = nextWorkflowConfig(custom, { strategy: 'custom', subagentHints: false });
    expect(off).toMatchObject({ profile: 'custom', claudeSubagentHints: false, httpMaxHistoryMessages: 7 });
  });

  it('turns a preset Custom when subagent hints move away from it', () => {
    expect(nextWorkflowConfig(workflowPreset('balanced'), { strategy: 'precision', subagentHints: false })).toMatchObject({
      profile: 'custom',
      claudeSubagentHints: false,
      httpMaxHistoryMessages: workflowPreset('precision').httpMaxHistoryMessages,
    });
  });

  it('ignores subagent hints under Manual', () => {
    expect(nextWorkflowConfig(workflowPreset('balanced'), { strategy: 'manual', subagentHints: true })).toEqual(
      workflowPreset('manual'),
    );
  });
});

describe('executionChanges', () => {
  it('is empty for an unchanged draft', () => {
    const c = executionChanges(base, { ...base }, workflowPreset('balanced'));
    expect(hasExecutionChanges(c)).toBe(false);
  });

  it('lists only what changed', () => {
    const c = executionChanges(base, { ...base, profileId: 'work', effort: 'high' }, workflowPreset('balanced'));
    expect(c).toEqual({ profileId: 'work', effort: 'high' });
  });

  it('includes auto-fix when its switch or rounds change', () => {
    const cur = { ...base, autoFix: false, autoFixRounds: 2 };
    expect(executionChanges(cur, { ...cur, autoFixRounds: 3 }, workflowPreset('balanced')).autoFix).toEqual({
      enabled: false,
      rounds: 3,
    });
    expect(executionChanges(cur, { ...cur, autoFix: true }, workflowPreset('balanced')).autoFix).toEqual({
      enabled: true,
      rounds: 2,
    });
  });
});

describe('selectedStrategyId', () => {
  it('maps disabled configs to Manual and keeps Custom', () => {
    expect(selectedStrategyId({ ...workflowPreset('balanced'), enabled: false })).toBe('manual');
    expect(selectedStrategyId(workflowPreset('custom'))).toBe('custom');
    expect(selectedStrategyId(workflowPreset('economy'))).toBe('economy');
  });
});
