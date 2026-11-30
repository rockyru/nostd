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
  /** Context lines shown under the question (e.g. the steps it asks about). */
  details?: string[];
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
        if (typeof o === 'string') {
          const trimmed = o.trim();
          if (!trimmed) return [];
          const sepIdx = trimmed.indexOf(' — ');
          if (sepIdx > 0) {
            return [
              {
                label: trimmed.slice(0, sepIdx).trim(),
                description: trimmed.slice(sepIdx + 3).trim() || undefined,
              },
            ];
          }
          return [{ label: trimmed }];
        }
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
    multiSelect: q.multiSelect === true || q.is_multi_select === true,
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

export interface QuickReplyOption {
  label: string;
  description?: string;
  reply: string;
  primary?: boolean;
}

export interface QuickReplyPanel {
  question: string;
  options: QuickReplyOption[];
}

/**
 * Detects when an assistant message ends by asking the user a question and
 * returns a structured question panel (matching the inline radio-list UI).
 */
export function extractQuickReplyPanel(assistantText: string): QuickReplyPanel | null {
  const trimmed = assistantText.trim();
  if (!trimmed) return null;

  const paragraphs = trimmed
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .filter(Boolean);
  const lastPara = paragraphs[paragraphs.length - 1] ?? '';
  if (!lastPara || lastPara.startsWith('```') || !lastPara.includes('?')) {
    return null;
  }

  const question = lastPara.replace(/`/g, '').replace(/\*\*/g, '').trim();
  const options = extractQuickReplies(assistantText);
  if (options.length === 0) return null;
  return { question, options };
}

/**
 * Detects when an assistant message ends by asking the user a question and
 * returns contextual quick-answer options.
 */
/** Every sentence ending in `?`, without Markdown emphasis, code ticks or list markers. */
function questionSentences(paragraph: string): string[] {
  const text = paragraph.replace(/`/g, '').replace(/\*\*/g, '');
  const out: string[] = [];
  // A question runs from the previous sentence break, list item or line start to its `?`.
  for (const m of text.matchAll(/[^.!?:\n]*\?/g)) {
    const q = m[0].replace(/^\s*(?:[-*+]|\d+[.)])\s+/, '').trim();
    if (q.length > 1) out.push(q);
  }
  return out;
}

function isOpenSentence(sentence: string): boolean {
  const q = sentence.toLowerCase().replace(/^(so|and|then|ok|okay|also|now|but)\b[,\s]*/, '');
  if (!q) return false;
  if (/^(who|whom|whose|what|which|where|when|why|how)\b/.test(q)) return true;
  // "Postgres or SQLite?" offers named alternatives, not a yes/no.
  return /\w\s+or\s+\w/.test(q) && !/\bor not\b/.test(q);
}

/**
 * True when the closing paragraph needs a typed answer: it asks for
 * information or a choice between named alternatives, or asks more than one
 * question (a single Yes/No would answer only one of them).
 */
export function isOpenQuestion(paragraph: string): boolean {
  const questions = questionSentences(paragraph);
  if (questions.length > 1) return true;
  return questions.length === 1 && isOpenSentence(questions[0]);
}

const LIST_MARKER_RE = /^\s*(?:[-*+]|\d+[.)])\s+/;

/**
 * Turns a closing paragraph that asks several questions into one wizard step
 * per question: Yes/No options for yes/no questions, a typed answer for open
 * ones. List items after a question become its details. Returns null for
 * zero or one question.
 */
export function extractQuestionWizard(assistantText: string): AgentQuestion[] | null {
  const paragraphs = assistantText
    .trim()
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .filter(Boolean);
  const lastPara = paragraphs[paragraphs.length - 1] ?? '';
  if (!lastPara || lastPara.startsWith('```')) return null;

  const steps: AgentQuestion[] = [];
  for (const rawLine of lastPara.split('\n')) {
    const line = rawLine.trim();
    if (!line) continue;
    const questions = questionSentences(line);
    if (questions.length === 0) {
      const prev = steps[steps.length - 1];
      if (prev && LIST_MARKER_RE.test(line)) {
        prev.details = [
          ...(prev.details ?? []),
          line.replace(LIST_MARKER_RE, '').replace(/`/g, '').replace(/\*\*/g, '').trim(),
        ];
      }
      continue;
    }
    for (const q of questions) {
      steps.push({
        question: q,
        multiSelect: false,
        options: isOpenSentence(q) ? [] : [{ label: 'Yes' }, { label: 'No' }],
      });
    }
  }
  return steps.length > 1 ? steps.slice(0, 8) : null;
}

export function extractQuickReplies(assistantText: string): QuickReplyOption[] {
  const trimmed = assistantText.trim();
  if (!trimmed) return [];

  // Look at the last non-empty paragraph (ignoring trailing code fences)
  const paragraphs = trimmed
    .split(/\n{2,}/)
    .map((p) => p.trim())
    .filter(Boolean);
  const lastPara = paragraphs[paragraphs.length - 1] ?? '';
  if (!lastPara || lastPara.startsWith('```') || !lastPara.includes('?')) {
    return [];
  }

  const lower = lastPara.toLowerCase();
  const options: QuickReplyOption[] = [];
  const pushUnique = (opt: QuickReplyOption) => {
    if (!options.some((o) => o.label.toLowerCase() === opt.label.toLowerCase())) {
      options.push(opt);
    }
  };

  // Open questions ("Who should get the alert?", "Which branch?") need a
  // typed answer, so no guessed chips. "How does it look?" keeps its own.
  const asksForFeedback = /\bhow (does|did)\b.*\b(look|feel|hold up)\b/.test(lower);
  if (!asksForFeedback && isOpenQuestion(lastPara)) return [];

  // Workflow-specific quick answers (commit / PR / merge / rebuild)
  const mentionsMerge =
    /\bcommit\b/.test(lower) && (/\bpr\b/.test(lower) || /\bmerge\b/.test(lower));
  const mentionsRebuild = /\brebuild\b/.test(lower);

  if (mentionsMerge && mentionsRebuild) {
    pushUnique({
      label: 'Commit, PR, merge & rebuild',
      description: 'Commit changes, open and merge a PR into main, and rebuild nostd.app.',
      reply: 'Yes, commit, open a PR, merge to main, and rebuild nostd.app.',
      primary: true,
    });
    pushUnique({
      label: 'Commit, PR & merge only',
      description: 'Land the changes on main without rebuilding the desktop app bundle.',
      reply: 'Commit, open a PR, and merge to main.',
    });
    pushUnique({
      label: 'Rebuild app only',
      description: 'Build a fresh nostd.app bundle locally before committing.',
      reply: 'Just rebuild nostd.app for now.',
    });
    pushUnique({
      label: 'Hold off for now',
      description: 'Keep changes local so we can make more adjustments first.',
      reply: 'Hold off for now, I want to make more changes.',
    });
    return options;
  }

  if (mentionsMerge) {
    pushUnique({
      label: 'Commit, PR & merge',
      description: 'Create a branch, open a PR, wait for CI, and squash-merge into main.',
      reply: 'Yes, commit, open a PR, and merge to main.',
      primary: true,
    });
    pushUnique({
      label: 'Hold off for now',
      description: 'Keep working locally without committing yet.',
      reply: 'Looks good, hold off on committing for now.',
    });
    return options;
  }

  if (mentionsRebuild) {
    pushUnique({
      label: 'Rebuild nostd.app',
      description: 'Compile a fresh release bundle with the latest edits.',
      reply: 'Yes, rebuild nostd.app.',
      primary: true,
    });
    pushUnique({
      label: 'Not yet',
      description: 'Skip rebuilding for now.',
      reply: 'Not yet, hold off on rebuilding.',
    });
    return options;
  }

  // Visual / feel feedback questions ("How does it look?", "How did it feel?")
  if (asksForFeedback) {
    pushUnique({
      label: 'Looks great',
      description: 'Happy with how it looks and behaves.',
      reply: 'Looks great!',
      primary: true,
    });
    pushUnique({
      label: 'Needs tweaks',
      description: 'Focus the prompt box to describe what to adjust.',
      reply: 'Needs a few tweaks:',
    });
    return options;
  }

  // Yes / No confirmation questions
  if (
    /\b(want me to|should i|would you like|ready to|shall i|do you want|proceed|continue|confirm)\b/.test(
      lower,
    )
  ) {
    pushUnique({
      label: 'Yes, go ahead',
      description: 'Proceed with the proposed action.',
      reply: 'Yes, go ahead.',
      primary: true,
    });
    pushUnique({
      label: 'No, hold off',
      description: 'Do not proceed yet.',
      reply: 'No, hold off for now.',
    });
    return options;
  }

  // Generic question fallback
  pushUnique({ label: 'Yes', reply: 'Yes.', primary: true });
  pushUnique({ label: 'No', reply: 'No.' });
  return options;
}
