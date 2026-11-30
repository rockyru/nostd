import { describe, expect, it } from 'vitest';
import {
  answerIsComplete,
  extractQuestions,
  extractQuickReplies,
  extractQuickReplyPanel,
  extractQuestionWizard,
  formatAnswers,
} from '../utils/agentQuestions';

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

  it('splits string options on em-dash into label and description', () => {
    const qs = extractQuestions({
      rawInput: {
        questions: [
          {
            question: 'Next step?',
            is_multi_select: false,
            options: ['Rebuild app — Compile a fresh release bundle', 'Plain option'],
          },
        ],
      },
    });
    expect(qs[0].options).toEqual([
      { label: 'Rebuild app', description: 'Compile a fresh release bundle' },
      { label: 'Plain option' },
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

describe('extractQuickReplies', () => {
  it('suggests commit/PR/merge and rebuild quick answers when asked', () => {
    const replies = extractQuickReplies(
      'All checks passed.\n\nWant me to rebuild nostd.app and commit, PR, and merge?',
    );
    expect(replies.map((r) => r.label)).toContain('Commit, PR, merge & rebuild');
    expect(replies[0].primary).toBe(true);
  });

  it('offers no Yes/No for open questions that need a typed answer', () => {
    expect(
      extractQuickReplies(
        'Before this goes to production I need one answer: who should get the alert email? It goes in PHONE_RECORDINGS_ALERT_TO.',
      ),
    ).toEqual([]);
    expect(extractQuickReplies('Which database should I use?')).toEqual([]);
    expect(extractQuickReplies('So, what port do you want?')).toEqual([]);
    expect(extractQuickReplies('Should I use Postgres or SQLite?')).toEqual([]);
    expect(extractQuickReplies('Do you want me to deploy it or not?')).not.toEqual([]);
    expect(extractQuickReplies('Is the build green?').map((o) => o.label)).toEqual(['Yes', 'No']);
  });

  it('offers no workflow chips for open questions that mention commit, merge or rebuild', () => {
    expect(extractQuickReplies('Which branch should I merge this commit into?')).toEqual([]);
    expect(extractQuickReplies('Why do you think the rebuild failed?')).toEqual([]);
    expect(
      extractQuickReplies('What should the commit message say before the PR merge and rebuild?'),
    ).toEqual([]);
    expect(extractQuickReplies('Should I commit, open a PR and merge?')[0]?.label).toBe(
      'Commit, PR & merge',
    );
    expect(extractQuickReplies('Want me to rebuild nostd.app?')[0]?.label).toBe('Rebuild nostd.app');
    expect(extractQuickReplies('How does it look now?')[0]?.label).toBe('Looks great');
  });

  it('offers no quick replies when the closing paragraph asks several questions', () => {
    const msg = [
      'Before I start:',
      '1. Which data centre is your KVM 2 in?',
      '2. Do I have your OK for these steps?',
      '- Minting a longer-lived temporary role to run the dump.',
      '- Changing the Hyperdrive config at cutover. That is the production switch.',
    ].join('\n');
    expect(extractQuickReplies(msg)).toEqual([]);
    expect(extractQuickReplyPanel(msg)).toBeNull();
    expect(extractQuickReplies('Should I deploy? Should I also tag it?')).toEqual([]);
    expect(extractQuickReplies('1. Should I proceed?')[0]?.label).toBe('Yes, go ahead');
  });

  it('suggests Yes/No for confirmation questions and returns empty for statements', () => {
    const yn = extractQuickReplies('Should I proceed with updating the schema?');
    expect(yn.map((r) => r.label)).toEqual(['Yes, go ahead', 'No, hold off']);
    expect(extractQuickReplies('All tests passed cleanly.')).toEqual([]);
  });
});

describe('extractQuestionWizard', () => {
  const msg = [
    'Here is the plan.',
    '',
    'Before I start:',
    '1. Which data centre is your KVM 2 in?',
    '2. Do I have your OK for these steps?',
    '- Minting a longer-lived temporary role to run the dump.',
    '- Changing the Hyperdrive config at cutover. That is the **production** switch.',
  ].join('\n');

  it('makes one step per question with typed or Yes/No answers and details', () => {
    const steps = extractQuestionWizard(msg);
    expect(steps).toHaveLength(2);
    expect(steps?.[0]).toMatchObject({
      question: 'Which data centre is your KVM 2 in?',
      options: [],
    });
    expect(steps?.[1]?.question).toBe('Do I have your OK for these steps?');
    expect(steps?.[1]?.options.map((o) => o.label)).toEqual(['Yes', 'No']);
    expect(steps?.[1]?.details).toEqual([
      'Minting a longer-lived temporary role to run the dump.',
      'Changing the Hyperdrive config at cutover. That is the production switch.',
    ]);
  });

  it('formats every answer with its question', () => {
    const steps = extractQuestionWizard(msg) ?? [];
    expect(
      formatAnswers(steps, [
        { selected: [], other: 'Frankfurt' },
        { selected: ['No'], other: '' },
      ]),
    ).toBe(
      'Here are my answers to your questions:\n- Which data centre is your KVM 2 in?\n  → Frankfurt\n- Do I have your OK for these steps?\n  → No',
    );
  });

  it('returns null for zero or one question and for code blocks', () => {
    expect(extractQuestionWizard('Should I proceed?')).toBeNull();
    expect(extractQuestionWizard('All done.')).toBeNull();
    expect(extractQuestionWizard('```\nA? B?\n```')).toBeNull();
  });
});
