/**
 * Parses "ask the user" tool calls (Claude Code `AskUserQuestion`) so the chat
 * can render them as interactive multiple-choice cards, and formats the
 * user's picks back into a prompt.
 *
 * Input shape: { questions: [{ question, header?, multiSelect?, options: [{ label, description? }] }] }
 */

export interface AgentQuestionOption {
  label: string;
  description?: string;
}

export interface AgentQuestion {
  question: string;
  header?: string;
  multiSelect: boolean;
  options: AgentQuestionOption[];
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function parseQuestion(v: unknown): AgentQuestion | null {
  const q = asRecord(v);
  if (!q || typeof q.question !== 'string' || !q.question.trim()) return null;
  const options: AgentQuestionOption[] = Array.isArray(q.options)
    ? q.options.flatMap((o) => {
        if (typeof o === 'string') return o.trim() ? [{ label: o }] : [];
        const r = asRecord(o);
        if (!r || typeof r.label !== 'string' || !r.label.trim()) return [];
        return [
          {
            label: r.label,
            description: typeof r.description === 'string' ? r.description : undefined,
          },
        ];
      })
    : [];
  return {
    question: q.question,
    header: typeof q.header === 'string' && q.header.trim() ? q.header : undefined,
    multiSelect: q.multiSelect === true,
    options,
  };
}

export function extractQuestions(update: unknown): AgentQuestion[] {
  const u = asRecord(update);
  if (!u) return [];
  const input = asRecord(u.rawInput ?? u.input ?? u.args);
  if (!input || !Array.isArray(input.questions)) return [];
  return input.questions.flatMap((q) => {
    const parsed = parseQuestion(q);
    return parsed ? [parsed] : [];
  });
}

/** One entry per question: chosen option labels plus optional free text. */
export interface QuestionAnswer {
  selected: string[];
  other: string;
}

export function answerIsComplete(a: QuestionAnswer | undefined): boolean {
  return !!a && (a.selected.length > 0 || a.other.trim().length > 0);
}

export function formatAnswers(questions: AgentQuestion[], answers: QuestionAnswer[]): string {
  const lines = questions.map((q, i) => {
    const a = answers[i] ?? { selected: [], other: '' };
    const parts = [...a.selected];
    if (a.other.trim()) parts.push(a.other.trim());
    return `- ${q.question}\n  → ${parts.length > 0 ? parts.join(', ') : '(no answer)'}`;
  });
  return `Here are my answers to your questions:\n${lines.join('\n')}`;
}
