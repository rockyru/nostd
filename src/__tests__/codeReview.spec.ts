import { describe, expect, it } from 'vitest';
import type { ReviewFinding } from '../ipc/types';
import { DEFAULT_AGENT_WORKFLOW_CONFIG, workflowPreset } from '../utils/agentWorkflow';
import {
  atOrAboveSeverity,
  buildFixPrompt,
  clampAutoFixRounds,
  isAutoFixEligible,
  formatSeveritySummary,
  lastTurnAssistantText,
  originalRequirements,
  reviewDepthForWorkflow,
  validationSummary,
} from '../utils/codeReview';

const finding = (over: Partial<ReviewFinding>): ReviewFinding => ({
  id: 'f',
  severity: 'medium',
  category: 'quality',
  title: 'Title',
  file: null,
  line: null,
  detail: '',
  suggestion: null,
  ...over,
});

describe('codeReview', () => {
  it('maps execution strategies to review depth', () => {
    expect(reviewDepthForWorkflow(workflowPreset('performance'))).toBe('light');
    expect(reviewDepthForWorkflow(DEFAULT_AGENT_WORKFLOW_CONFIG)).toBe('standard');
    expect(reviewDepthForWorkflow(workflowPreset('economy'))).toBe('focused');
    expect(reviewDepthForWorkflow(workflowPreset('precision'))).toBe('deep');
    expect(reviewDepthForWorkflow(workflowPreset('manual'))).toBe('standard');
  });

  it('summarises severities highest first', () => {
    const fs = [finding({ severity: 'low' }), finding({ severity: 'high' }), finding({ severity: 'medium' }), finding({ severity: 'medium' })];
    expect(formatSeveritySummary(fs)).toBe('1 high · 2 medium · 1 low');
    expect(formatSeveritySummary([])).toBe('');
  });

  it('extracts requirements, last-turn assistant text and validation commands', () => {
    const items = [
      { id: 'u1', kind: 'user', text: 'add a bounded queue' },
      { id: 'a1', kind: 'assistant', text: 'done' },
      { id: 't1', kind: 'tool', title: 'pnpm test', status: 'completed', raw: { kind: 'execute' } },
      { id: 't2', kind: 'tool', title: 'git status', status: 'completed', raw: { kind: 'execute' } },
      { id: 'u2', kind: 'user', text: 'review it' },
      { id: 'a2', kind: 'assistant', text: 'part 1' },
      { id: 'a3', kind: 'assistant', text: 'part 2' },
    ];
    expect(originalRequirements(items)).toBe('add a bounded queue');
    expect(lastTurnAssistantText(items)).toBe('part 1\npart 2');
    expect(validationSummary(items)).toBe('pnpm test — completed');
    expect(validationSummary([])).toBeNull();
  });

  it('builds a fix prompt that lists each finding with location and suggestion', () => {
    const prompt = buildFixPrompt([
      finding({ severity: 'high', title: 'Unbounded queue', file: 'src/m.rs', line: 142, detail: 'grows', suggestion: 'bound it' }),
      finding({ severity: 'low', title: 'Unused const' }),
    ]);
    expect(prompt).toContain('1. [high] Unbounded queue (src/m.rs:142)');
    expect(prompt).toContain('Suggested fix: bound it');
    expect(prompt).toContain('2. [low] Unused const');
    expect(prompt).toContain('explain why instead of changing the code');
  });

  it('allows the auto-fix loop only on metered API billing', () => {
    expect(isAutoFixEligible('api-metered')).toBe(true);
    expect(isAutoFixEligible('subscription')).toBe(false);
    expect(isAutoFixEligible('local')).toBe(false);
    expect(isAutoFixEligible('unknown')).toBe(false);
    expect(isAutoFixEligible(undefined)).toBe(false);
  });

  it('clamps fix rounds to 1–5 and filters by minimum severity', () => {
    expect(clampAutoFixRounds(0)).toBe(1);
    expect(clampAutoFixRounds(9)).toBe(5);
    expect(clampAutoFixRounds(Number.NaN)).toBe(2);
    expect(atOrAboveSeverity('high', 'medium')).toBe(true);
    expect(atOrAboveSeverity('medium', 'medium')).toBe(true);
    expect(atOrAboveSeverity('low', 'medium')).toBe(false);
    expect(atOrAboveSeverity('low', null)).toBe(true);
    expect(atOrAboveSeverity('info', 'bogus')).toBe(true);
  });
});

describe('buildApprovalCommitMessage', () => {
  it('summarises rounds, fixed and dismissed findings', async () => {
    const { buildApprovalCommitMessage } = await import('../utils/codeReview');
    const f = (id: string) => ({ id, severity: 'high', category: 'quality', title: id, file: null, line: null, detail: '', suggestion: null }) as never;
    const msg = buildApprovalCommitMessage([
      { sourceTitle: 'Add queue\nmore', depth: 'standard', round: 1, dismissedIds: [], report: { findings: [f('a'), f('b')] } },
      { sourceTitle: 'Add queue\nmore', depth: 'standard', round: 2, dismissedIds: ['c'], report: { findings: [f('c')] } },
    ]);
    expect(msg).toBe(
      'Add queue\n\nReviewed by nostd: standard review, 2 rounds.\nFindings addressed in earlier rounds: 2.\nFindings dismissed by the approver: 1.',
    );
    expect(buildApprovalCommitMessage([])).toBe('');
  });
});

describe('resolveReviewer', () => {
  it('falls back to the session provider and ignores models for "same"', async () => {
    const { resolveReviewer } = await import('../utils/codeReview');
    expect(resolveReviewer({}, 'balanced', 'codex')).toEqual({ provider: 'codex', model: null });
    expect(resolveReviewer({ balanced: { provider: 'same', model: 'opus' } }, 'balanced', 'codex')).toEqual({
      provider: 'codex',
      model: null,
    });
    const by = { precision: { provider: 'claude-terminal' as const, model: ' opus ' } };
    expect(resolveReviewer(by, 'precision', 'codex')).toEqual({ provider: 'claude-terminal', model: 'opus' });
    expect(resolveReviewer(by, 'economy', 'codex')).toEqual({ provider: 'codex', model: null });
    expect(
      resolveReviewer({ manual: { provider: 'claude-terminal', model: 'default' } }, 'manual', 'codex'),
    ).toEqual({ provider: 'claude-terminal', model: null });
  });
});

describe('reviewMarkersForFile', () => {
  it('matches normalised paths and builds hover text', async () => {
    const { reviewMarkersForFile } = await import('../utils/codeReview');
    const base = { category: 'quality', detail: 'Why', suggestion: 'Do X' };
    const markers = reviewMarkersForFile(
      [
        { ...base, id: 'a', severity: 'high', title: 'A', file: './src/a.ts', line: 4 },
        { ...base, id: 'b', severity: 'low', title: 'B', file: 'src\\a.ts', line: null },
        { ...base, id: 'c', severity: 'low', title: 'C', file: 'src/b.ts', line: 1 },
        { ...base, id: 'd', severity: 'low', title: 'D', file: null, line: 1 },
      ] as never,
      'src/a.ts',
    );
    expect(markers.map((m) => [m.id, m.line])).toEqual([
      ['a', 4],
      ['b', 1],
    ]);
    expect(markers[0].message).toBe('nostd review · high: A\n\nWhy\n\nSuggested fix: Do X');
  });
});

describe('pullQualityGate', () => {
  it('blocks on critical/high findings or failed CI and passes only when both pass', async () => {
    const { pullQualityGate } = await import('../utils/codeReview');
    const f = (severity: string) => ({ id: severity, severity, category: 'quality', title: 't', file: null, line: null, detail: '', suggestion: null }) as never;
    const done = (open: never[]) => ({ status: 'done' as const, report: { parseError: null }, open });
    const ok = { status: 'completed', conclusion: 'success' };

    expect(pullQualityGate(null, null).state).toBe('none');
    expect(pullQualityGate(done([]), ok).state).toBe('pass');
    expect(pullQualityGate(done([f('low')]), ok).state).toBe('pass');
    expect(pullQualityGate(done([f('high')]), ok).state).toBe('fail');
    expect(pullQualityGate(done([]), { status: 'completed', conclusion: 'failure' }).state).toBe('fail');
    expect(pullQualityGate(done([]), { status: 'in_progress', conclusion: null }).state).toBe('pending');
    expect(pullQualityGate({ status: 'running', report: null, open: [] }, ok).state).toBe('pending');
    expect(pullQualityGate({ status: 'done', report: { parseError: 'x' }, open: [] }, ok).state).toBe('fail');
    expect(pullQualityGate(done([]), null).state).toBe('none');
  });
});

describe('buildApprovalPullBody', () => {
  it('lists the summary, rounds, addressed and dismissed findings', async () => {
    const { buildApprovalPullBody } = await import('../utils/codeReview');
    const f = (id: string, severity = 'high') => ({ id, severity, category: 'quality', title: `T-${id}`, file: null, line: null, detail: '', suggestion: null }) as never;
    const body = buildApprovalPullBody([
      { sourceTitle: 'x', depth: 'deep', round: 1, dismissedIds: ['b'], report: { findings: [f('a'), f('b')] } },
      { sourceTitle: 'x', depth: 'deep', round: 2, dismissedIds: ['c'], report: { summary: 'Looks good.', findings: [f('c', 'low')] } },
    ]);
    expect(body).toBe(
      [
        'Looks good.',
        '',
        '## Review',
        '- Deep AI review, 2 rounds; approved by a person in nostd.',
        '',
        '### Addressed in earlier rounds',
        '- [high] T-a',
        '',
        '### Dismissed by the approver',
        '- [low] T-c',
      ].join('\n'),
    );
  });
});
