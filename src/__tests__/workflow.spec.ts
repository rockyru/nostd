import { describe, expect, it } from 'vitest';
import type { StageRun, WorkflowGate } from '../ipc/types';
import {
  WORKFLOW_MODES,
  WORKFLOW_MODE_LABEL,
  approvalLabel,
  gateIcon,
  gateStatusText,
  gatesErrorText,
  gatesSummary,
  isGatesUnmet,
  isWorkflowMode,
  planTemplate,
  sortedStages,
  workflowModeLabel,
} from '../utils/workflow';

const met: WorkflowGate = { key: 'spec_approved', label: 'Spec approved', met: true, detail: 'ok' };
const unmet: WorkflowGate = { key: 'plan_approved', label: 'Plan approved', met: false, detail: 'stale' };

describe('workflow gate display', () => {
  it('never reports a pass for a gate that was not evaluated', () => {
    expect(gateStatusText(null)).toBe('Not checked');
    expect(gateStatusText(undefined)).toBe('Not checked');
    expect(gateIcon(null)).toBe('–');
    expect(gatesSummary('spec_lean', null)).toBe('Gates not checked yet.');
  });

  it('pairs text with an icon for met and unmet gates', () => {
    expect([gateStatusText(met), gateIcon(met)]).toEqual(['Met', '✓']);
    expect([gateStatusText(unmet), gateIcon(unmet)]).toEqual(['Not met', '✕']);
  });

  it('summarises counts without percentages', () => {
    expect(gatesSummary('direct', [])).toBe('Direct mode adds no gates.');
    expect(gatesSummary('spec_full', [met, met])).toBe('All gates met.');
    const s = gatesSummary('spec_full', [met, unmet]);
    expect(s).toBe('1 of 2 gates not met.');
    expect(s).not.toContain('%');
  });

  it('recognises the structured gate error and renders one line per gate', () => {
    const err = { code: 'GATES_UNMET', message: 'x', gates: ['Plan approved: stale'] };
    expect(isGatesUnmet(err)).toBe(true);
    expect(isGatesUnmet({ code: 'CONFLICT', message: 'x' })).toBe(false);
    expect(isGatesUnmet({ code: 'GATES_UNMET', message: 'x' })).toBe(false);
    expect(gatesErrorText(err)).toBe('The task run cannot be started yet. Unmet gates:\n• Plan approved: stale');
  });
});

describe('workflow modes and stages', () => {
  it('labels every mode with text', () => {
    expect(WORKFLOW_MODES.map((m) => WORKFLOW_MODE_LABEL[m])).toEqual([
      'Direct',
      'Plan first',
      'Spec-driven (lean)',
      'Spec-driven (full)',
    ]);
    expect(workflowModeLabel(null)).toBe('Direct');
    expect(workflowModeLabel('spec_full')).toBe('Spec-driven (full)');
    expect(isWorkflowMode('plan_first')).toBe(true);
    expect(isWorkflowMode('custom')).toBe(false);
  });

  it('orders recorded stages by sequence', () => {
    const s = (sequence: number, stage: StageRun['stage']): StageRun => ({
      id: String(sequence),
      taskId: 't',
      runId: null,
      stage,
      state: 'completed',
      skippedReason: null,
      sequence,
      startedMs: 0,
      endedMs: null,
    });
    expect(sortedStages([s(3, 'implement'), s(1, 'specify'), s(2, 'plan')]).map((x) => x.stage)).toEqual([
      'specify',
      'plan',
      'implement',
    ]);
  });

  it('marks superseded approvals', () => {
    const a = {
      id: 'a',
      targetKind: 'spec' as const,
      targetId: 's',
      fingerprint: 'f',
      specFingerprint: null,
      decision: 'approved' as const,
      note: null,
      decidedMs: 1,
      supersededMs: null,
      supersededReason: null,
    };
    expect(approvalLabel(a)).toBe('Spec approved');
    expect(approvalLabel({ ...a, targetKind: 'plan', supersededMs: 2 })).toBe('Plan approved (superseded)');
  });

  it('builds the plan template from spec-driven §7', () => {
    const t = planTemplate('SPEC-001', 'Login', 'abcdef0123456789');
    expect(t.startsWith('# Plan: Login\n')).toBe(true);
    expect(t).toContain('SPEC-001 at spec.md abcdef012345');
    for (const h of [
      'Approved specification revision',
      'Architecture',
      'Affected repositories',
      'Data and contracts',
      'Migration strategy',
      'Security considerations',
      'Validation matrix',
      'Rollout and rollback',
      'Dependencies and risks',
    ]) {
      expect(t).toContain(`## ${h}`);
    }
  });
});
