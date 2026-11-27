import { classifyToolStep, extractStepTarget, type ToolStepLike } from './turnSummary';

/** Minimal shape of a timeline item needed to compute live telemetry. */
export interface TelemetryItem extends ToolStepLike {
  kind: string;
  text?: string;
}

export type TelemetryPhase =
  | 'thinking'
  | 'analyzing'
  | 'searching'
  | 'editing'
  | 'running-commands'
  | 'writing'
  | 'compacting';

export interface TurnTelemetryStep {
  id: string;
  title: string;
  category: ReturnType<typeof classifyToolStep>;
  status: 'running' | 'done' | 'failed';
}

export interface TurnTelemetry {
  phase: TelemetryPhase;
  headline: string;
  commandCount: number;
  filesInspected: number;
  filesEdited: number;
  /** Rough output-token estimate (≈4 chars per token) for streamed text. */
  approxTokens: number;
  currentStep: string | null;
  recentSteps: TurnTelemetryStep[];
}

const HEADLINES: Record<TelemetryPhase, string> = {
  thinking: 'Thinking',
  analyzing: 'Analyzing project',
  searching: 'Searching codebase',
  editing: 'Editing files',
  'running-commands': 'Running commands',
  writing: 'Writing response',
  compacting: 'Compacting conversation',
};

const FAILED = new Set(['failed', 'error', 'cancelled', 'canceled', 'denied']);
const RUNNING = new Set(['in_progress', 'running', 'started', 'executing', 'pending', 'queued']);

function stepStatus(status?: string): TurnTelemetryStep['status'] {
  const s = (status ?? 'pending').toLowerCase();
  if (FAILED.has(s)) return 'failed';
  if (RUNNING.has(s)) return 'running';
  return 'done';
}

const PHASE_BY_CATEGORY: Record<ReturnType<typeof classifyToolStep>, TelemetryPhase> = {
  read: 'analyzing',
  search: 'searching',
  edit: 'editing',
  command: 'running-commands',
  other: 'analyzing',
};

const STEP_VERB: Record<ReturnType<typeof classifyToolStep>, string> = {
  read: 'Reading',
  search: 'Searching',
  edit: 'Editing',
  command: 'Running',
  other: '',
};

/**
 * Summarizes the in-flight turn (everything after the last user prompt) into
 * compact execution telemetry, instead of a bare "Thinking" label.
 */
export function computeTurnTelemetry(
  items: TelemetryItem[],
  options: { workspaceRoot?: string | null; compacting?: boolean; maxRecent?: number } = {},
): TurnTelemetry {
  let start = 0;
  for (let i = items.length - 1; i >= 0; i -= 1) {
    if (items[i].kind === 'user') {
      start = i + 1;
      break;
    }
  }
  const turn = items.slice(start);

  let commandCount = 0;
  const inspected = new Set<string>();
  const edited = new Set<string>();
  let chars = 0;
  const steps: TurnTelemetryStep[] = [];

  for (const item of turn) {
    if (item.kind === 'assistant' || item.kind === 'thought') {
      chars += item.text?.length ?? 0;
      continue;
    }
    if (item.kind !== 'tool') continue;
    const category = classifyToolStep(item);
    const target = extractStepTarget(item, options.workspaceRoot);
    if (category === 'command') commandCount += 1;
    if ((category === 'read' || category === 'search') && target) inspected.add(target);
    if (category === 'edit' && target) edited.add(target);
    const verb = STEP_VERB[category];
    const title = target ? (verb ? `${verb} ${target}` : target) : (item.title ?? 'Tool step');
    steps.push({ id: item.id, title, category, status: stepStatus(item.status) });
  }

  const last = turn[turn.length - 1];
  let phase: TelemetryPhase = 'thinking';
  if (options.compacting) {
    phase = 'compacting';
  } else if (last?.kind === 'assistant') {
    phase = 'writing';
  } else if (last?.kind === 'tool') {
    phase = PHASE_BY_CATEGORY[classifyToolStep(last)];
  }

  const running = [...steps].reverse().find((s) => s.status === 'running');
  const lastStep = steps[steps.length - 1];
  const currentStep =
    running?.title ?? (last?.kind === 'tool' && lastStep ? lastStep.title : null);

  return {
    phase,
    headline: HEADLINES[phase],
    commandCount,
    filesInspected: inspected.size,
    filesEdited: edited.size,
    approxTokens: Math.round(chars / 4),
    currentStep,
    recentSteps: steps.slice(-(options.maxRecent ?? 6)),
  };
}

export function formatElapsed(ms: number): string {
  const total = Math.max(0, Math.floor(ms / 1000));
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  const mm = String(m).padStart(2, '0');
  const ss = String(s).padStart(2, '0');
  return h > 0 ? `${h}:${mm}:${ss}` : `${mm}:${ss}`;
}

export function formatTokenCount(n: number): string {
  if (n < 1000) return String(n);
  if (n < 10_000) return `${(n / 1000).toFixed(1)}k`;
  if (n < 1_000_000) return `${Math.round(n / 1000)}k`;
  return `${(n / 1_000_000).toFixed(1)}M`;
}

/** Colour tone for usage meters as limits approach. */
export type UsageTone = 'ok' | 'warn' | 'danger';

/** Lime while comfortable, amber from 70%, red from 90%. */
export function usageTone(pct: number): UsageTone {
  if (pct >= 90) return 'danger';
  if (pct >= 70) return 'warn';
  return 'ok';
}
