import { describe, expect, it } from 'vitest';
import { normalizeAgentWorkflowConfig, workflowPreset } from '../utils/agentWorkflow';
import {
  MAX_CONTEXT_QUERY_CHARS,
  contextAttachmentName,
  contextStrategyFor,
  formatContextStrategy,
  formatContextWarning,
  formatEvidenceLocation,
  formatExcludedCounts,
  formatPackageTokens,
  formatReasonCode,
  formatTokenCount,
  isInsufficientBudget,
  lastPromptText,
  parseExplicitPaths,
} from '../utils/contextPackage';

describe('context package formatting', () => {
  it('maps the execution strategy without a second enum', () => {
    expect(contextStrategyFor(workflowPreset('economy'))).toBe('economy');
    expect(contextStrategyFor(workflowPreset('precision'))).toBe('precision');
    expect(contextStrategyFor(workflowPreset('manual'))).toBe('manual');
    expect(contextStrategyFor({ ...workflowPreset('balanced'), profile: 'custom' })).toBe('balanced');
    expect(contextStrategyFor(normalizeAgentWorkflowConfig(null))).toBe('balanced');
    expect(formatContextStrategy('manual')).toContain('explicit paths only');
  });

  it('formats locations, reasons and token estimates', () => {
    expect(formatEvidenceLocation({ relativePath: 'src/a.ts', startLine: 3, endLine: 9, kind: 'code' })).toBe(
      'src/a.ts:3-9',
    );
    expect(formatEvidenceLocation({ relativePath: 'src/a.ts', startLine: 4, endLine: 4, kind: 'code' })).toBe(
      'src/a.ts:4',
    );
    expect(formatEvidenceLocation({ relativePath: 'src/a.ts', startLine: 1, endLine: 8, kind: 'diff' })).toBe(
      'src/a.ts (diff)',
    );
    expect(formatReasonCode('lexical_match')).toBe('lexical');
    expect(formatReasonCode('required_instruction')).toBe('instructions');
    expect(formatReasonCode('something_new')).toBe('something_new');
    expect(formatTokenCount(950)).toBe('950');
    expect(formatTokenCount(1000)).toBe('1k');
    expect(formatTokenCount(1370)).toBe('1.4k');
    expect(formatTokenCount(24000)).toBe('24k');
    expect(formatPackageTokens({ estimatedTokens: 1370, budget: 12000 })).toBe('~1.4k / 12k est. tokens');
  });

  it('shows excluded counts only, sorted, without zeros', () => {
    expect(formatExcludedCounts({ secrets: 2, budget: 0, denied: 1, custom: 3 })).toEqual([
      '3 custom',
      '1 denied by policy',
      '2 possible secrets',
    ]);
    expect(formatExcludedCounts({})).toEqual([]);
  });

  it('strips warning codes and detects insufficient budget', () => {
    expect(formatContextWarning('stale_evidence: 1 candidate(s) changed')).toBe('1 candidate(s) changed');
    expect(formatContextWarning('plain text')).toBe('Plain text');
    expect(isInsufficientBudget('Invalid input: insufficient_budget: required instructions need 900')).toBe(true);
    expect(isInsufficientBudget('Operation canceled')).toBe(false);
  });

  it('parses explicit paths and picks the last prompt of the session', () => {
    expect(parseExplicitPaths(' src/a.ts, docs/b.md\nsrc/a.ts ,, ')).toEqual(['src/a.ts', 'docs/b.md']);
    expect(parseExplicitPaths(Array.from({ length: 40 }, (_, i) => `f${i}.ts`).join(','))).toHaveLength(32);
    const prompts = [
      { sessionId: 's1', text: 'first' },
      { sessionId: 's2', text: 'other' },
      { sessionId: 's1', text: 'x'.repeat(MAX_CONTEXT_QUERY_CHARS + 10) },
    ];
    expect(lastPromptText(prompts, 's1')).toHaveLength(MAX_CONTEXT_QUERY_CHARS);
    expect(lastPromptText(prompts, 's2')).toBe('other');
    expect(lastPromptText(prompts, null)).toBe('');
    expect(lastPromptText(prompts, 'none')).toBe('');
    expect(contextAttachmentName({ packageId: '0f3c2a1b-0000-4000' })).toBe('nostd-context-0f3c2a1b.md');
  });
});
