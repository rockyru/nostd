import { describe, expect, it } from 'vitest';
import { answerIsComplete, extractQuestions, formatAnswers } from '../utils/agentQuestions';

describe('extractQuestions', () => {
  it('parses AskUserQuestion input', () => {
    const qs = extractQuestions({
      sessionUpdate: 'tool_call',
      title: 'AskUserQuestion',
      rawInput: {
        questions: [
          {
            question: 'Which database?',
            header: 'DB',
            multiSelect: false,
            options: [{ label: 'Postgres', description: 'Relational' }, { label: 'SQLite' }],
          },
          { question: 'Features?', multiSelect: true, options: ['Auth', '', { nope: 1 }] },
          { question: '' },
        ],
      },
    });
    expect(qs).toEqual([
      {
        question: 'Which database?',
        header: 'DB',
        multiSelect: false,
        options: [{ label: 'Postgres', description: 'Relational' }, { label: 'SQLite', description: undefined }],
      },
      { question: 'Features?', header: undefined, multiSelect: true, options: [{ label: 'Auth' }] },
    ]);
  });

  it('ignores other tools', () => {
    expect(extractQuestions({ rawInput: { command: 'ls' } })).toEqual([]);
    expect(extractQuestions(null)).toEqual([]);
  });
});

describe('formatAnswers', () => {
  it('lists each question with picks and free text', () => {
    const qs = extractQuestions({
      rawInput: {
        questions: [
          { question: 'Which database?', options: [{ label: 'Postgres' }] },
          { question: 'Features?', multiSelect: true, options: [{ label: 'Auth' }, { label: 'Billing' }] },
        ],
      },
    });
    const text = formatAnswers(qs, [
      { selected: ['Postgres'], other: '' },
      { selected: ['Auth', 'Billing'], other: 'and audit logs' },
    ]);
    expect(text).toContain('- Which database?\n  → Postgres');
    expect(text).toContain('→ Auth, Billing, and audit logs');
  });

  it('treats free text alone as a complete answer', () => {
    expect(answerIsComplete({ selected: [], other: '  ' })).toBe(false);
    expect(answerIsComplete({ selected: [], other: 'custom' })).toBe(true);
  });
});
