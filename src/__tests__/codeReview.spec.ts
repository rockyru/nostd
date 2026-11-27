import { describe, expect, it } from 'vitest';
import type { ReviewFinding } from '../ipc/types';
import { DEFAULT_AGENT_WORKFLOW_CONFIG, workflowPreset } from '../utils/agentWorkflow';
import {
  buildFixPrompt,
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
});
