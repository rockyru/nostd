import { classifyToolStep, extractStepTarget, type ToolCategory, type ToolStepLike } from './turnSummary';
import { formatTokenCount } from './turnTelemetry';

export interface ExecutionTimelineItem extends ToolStepLike {
  id: string;
  kind: 'thought' | 'tool';
  text?: string;
  raw?: unknown;
}

export interface ExecutionPhaseRow {
  id: string;
  label: string;
  detail: string;
  status: 'run' | 'ok' | 'fail';
}

export interface ExecutionTimelineSummary {
  status: 'run' | 'ok' | 'fail';
  headline: string;
  uniqueFilesCount: number;
  commandCount: number;
  thoughtCount: number;
  toolCount: number;
  subagentCount: number;
  approxTokens: number;
  metricsLabel: string;
  phases: ExecutionPhaseRow[];
}

const FAILED_STATUSES = new Set(['failed', 'error', 'cancelled', 'canceled', 'denied']);
const RUNNING_STATUSES = new Set([
  'in_progress',
  'running',
  'started',
  'executing',
  'pending',
  'queued',
  'waiting',
]);

function normalizeStatus(status?: string): 'run' | 'ok' | 'fail' {
  const s = (status ?? 'completed').toLowerCase();
  if (FAILED_STATUSES.has(s)) return 'fail';
  if (RUNNING_STATUSES.has(s)) return 'run';
  return 'ok';
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function unwrapRawUpdate(raw: unknown): Record<string, unknown> | null {
  const root = asRecord(raw);
  if (!root) return null;
  return asRecord(root.update) ?? root;
}

export function isDelegationToolStep(step: ToolStepLike): boolean {
  const upd = unwrapRawUpdate(step.raw);
  const rawName = String(upd?.toolName ?? upd?.name ?? '').toLowerCase();
  const title = (step.title ?? '').toLowerCase();
  return (
    /\b(invoke_subagent|subagent|run_workflow|swarm|dispatch_agent)\b/.test(rawName) ||
    rawName === 'task' ||
    rawName === 'agent' ||
    /^(task|agent|subagent|delegate|invoke subagent)\b/.test(title)
  );
}

function estimateRawTextChars(item: ExecutionTimelineItem): number {
  if (item.kind === 'thought') {
    return item.text?.length ?? 0;
  }
  let chars = item.title?.length ?? 0;
  const upd = unwrapRawUpdate(item.raw);
  if (!upd) return chars;

  const input = asRecord(upd.rawInput) ?? asRecord(upd.args) ?? asRecord(upd.input);
  if (input) {
    for (const val of Object.values(input)) {
      if (typeof val === 'string') chars += val.length;
    }
  }
  if (Array.isArray(upd.content)) {
    for (const part of upd.content) {
      const rec = asRecord(asRecord(part)?.content) ?? asRecord(part);
      if (rec && typeof rec.text === 'string') {
        chars += rec.text.length;
      }
    }
  } else if (typeof upd.rawOutput === 'string') {
    chars += upd.rawOutput.length;
  } else if (asRecord(upd.rawOutput) && typeof asRecord(upd.rawOutput)?.output === 'string') {
    chars += (asRecord(upd.rawOutput)?.output as string).length;
  }
  return chars;
}

function pathBasename(path: string): string {
  const parts = path.split('/').filter(Boolean);
  return parts[parts.length - 1] ?? path;
}

const AREA_MATCHERS: ReadonlyArray<{ pattern: RegExp; idle: string; running: string }> = [
  { pattern: /(?:^|\/)agents?(?:\/|$)/i, idle: 'Inspect agent architecture', running: 'Inspecting agent architecture' },
  { pattern: /(?:^|\/)commands?(?:\/|$)/i, idle: 'Review IPC command handlers', running: 'Reviewing IPC command handlers' },
  { pattern: /(?:^|\/)(?:components|features|stores)(?:\/|$)/i, idle: 'Inspect workspace components', running: 'Inspecting workspace components' },
  { pattern: /(?:^|\/)(?:integrations|providers?)(?:\/|$)/i, idle: 'Review provider integrations', running: 'Reviewing provider integrations' },
  { pattern: /(?:^|\/)(?:ssh|servers|ops|github)(?:\/|$)/i, idle: 'Inspect operations modules', running: 'Inspecting operations modules' },
  { pattern: /(?:^|\/)(?:__tests__|tests?)(?:\/|$)/i, idle: 'Inspect test coverage', running: 'Inspecting test coverage' },
];

function classifyReadArea(targetPath: string): { key: string; idle: string; running: string } {
  for (const matcher of AREA_MATCHERS) {
    if (matcher.pattern.test(targetPath)) {
      return {
        key: matcher.idle,
        idle: matcher.idle,
        running: matcher.running,
      };
    }
  }
  return {
    key: 'project-files',
    idle: 'Inspect project files',
    running: 'Inspecting project files',
  };
}

function formatTargetsDetail(targets: string[], showFullSinglePath: boolean): string {
  const unique = Array.from(new Set(targets.filter(Boolean)));
  if (unique.length === 0) return '';
  if (unique.length === 1) {
    return showFullSinglePath ? unique[0] : pathBasename(unique[0]);
  }
  const basenames = Array.from(new Set(unique.map(pathBasename)));
  if (basenames.length <= 4) {
    return basenames.join(', ');
  }
  return `${basenames.slice(0, 3).join(', ')} +${basenames.length - 3} more`;
}

function firstThoughtLine(text?: string): string {
  if (!text) return '';
  const cleaned = text
    .replace(/\s+/g, ' ')
    .trim();
  if (!cleaned) return '';
  return cleaned.length > 76 ? `${cleaned.slice(0, 73)}…` : cleaned;
}

interface DraftPhase {
  key: string;
  kind: 'read' | 'search' | 'command' | 'delegate' | 'edit' | 'thought' | 'other';
  idleLabel: string;
  runningLabel: string;
  targets: string[];
  statuses: Array<'run' | 'ok' | 'fail'>;
  count: number;
}

function mergePhaseStatus(statuses: Array<'run' | 'ok' | 'fail'>): 'run' | 'ok' | 'fail' {
  if (statuses.includes('run')) return 'run';
  if (statuses.includes('fail')) return 'fail';
  return 'ok';
}

function buildPhaseRow(phase: DraftPhase, index: number): ExecutionPhaseRow {
  const status = mergePhaseStatus(phase.statuses);
  const label = status === 'run' ? phase.runningLabel : phase.idleLabel;
  let detail = '';
  if (phase.kind === 'read') {
    detail = formatTargetsDetail(phase.targets, phase.targets.length === 1);
  } else if (phase.kind === 'search' || phase.kind === 'command' || phase.kind === 'delegate') {
    const uniq = Array.from(new Set(phase.targets.filter(Boolean)));
    if (uniq.length === 1) detail = uniq[0];
    else if (uniq.length > 1) detail = `${uniq.slice(0, 2).join(' · ')}${uniq.length > 2 ? ` +${uniq.length - 2}` : ''}`;
  } else {
    detail = formatTargetsDetail(phase.targets, true);
  }
  return {
    id: `phase-${index}-${phase.key}`,
    label,
    detail: detail || `${phase.count} ${phase.count === 1 ? 'step' : 'steps'}`,
    status,
  };
}

/**
 * Consolidates consecutive `thought` + plain `tool` timeline items into a single
 * expandable execution timeline card with logical phase rows, unique file counts,
 * and rough token estimates.
 */
export function summarizeExecutionTimeline(
  items: readonly ExecutionTimelineItem[],
  options: { workspaceRoot?: string | null; isLive?: boolean } = {},
): ExecutionTimelineSummary {
  const uniqueFiles = new Set<string>();
  let commandCount = 0;
  let thoughtCount = 0;
  let toolCount = 0;
  let subagentCount = 0;
  let totalChars = 0;

  const itemStatuses: Array<'run' | 'ok' | 'fail'> = [];
  const draftPhases: DraftPhase[] = [];

  for (const item of items) {
    totalChars += estimateRawTextChars(item);

    if (item.kind === 'thought') {
      thoughtCount += 1;
      const st: 'run' | 'ok' = options.isLive ? 'run' : 'ok';
      itemStatuses.push(st);
      continue;
    }

    toolCount += 1;
    const st = normalizeStatus(item.status);
    itemStatuses.push(st);

    const isDelegate = isDelegationToolStep(item);
    const category: ToolCategory = classifyToolStep(item);
    const target = extractStepTarget(item, options.workspaceRoot);

    if (isDelegate) subagentCount += 1;
    if (category === 'command') commandCount += 1;
    if (category === 'read' && target) uniqueFiles.add(target);

    let bucketKey = '';
    let phaseKind: DraftPhase['kind'] = 'other';
    let idleLabel = 'Run step';
    let runningLabel = 'Running step';

    if (isDelegate) {
      bucketKey = 'delegate';
      phaseKind = 'delegate';
      idleLabel = 'Delegate subagent task';
      runningLabel = 'Delegating subagent task';
    } else if (category === 'read') {
      const area = classifyReadArea(target);
      bucketKey = `read:${area.key}`;
      phaseKind = 'read';
      idleLabel = area.idle;
      runningLabel = area.running;
    } else if (category === 'search') {
      bucketKey = 'search';
      phaseKind = 'search';
      idleLabel = 'Search codebase';
      runningLabel = 'Searching codebase';
    } else if (category === 'command') {
      bucketKey = 'command';
      phaseKind = 'command';
      idleLabel = 'Run project commands';
      runningLabel = 'Running command';
    } else if (category === 'edit') {
      bucketKey = 'edit';
      phaseKind = 'edit';
      idleLabel = 'Modify files';
      runningLabel = 'Modifying files';
    } else {
      bucketKey = 'other';
      phaseKind = 'other';
      idleLabel = 'Execute tool step';
      runningLabel = 'Executing tool step';
    }

    const lastPhase = draftPhases[draftPhases.length - 1];
    if (lastPhase && lastPhase.key === bucketKey) {
      lastPhase.statuses.push(st);
      lastPhase.count += 1;
      if (target) lastPhase.targets.push(target);
    } else {
      draftPhases.push({
        key: bucketKey,
        kind: phaseKind,
        idleLabel,
        runningLabel,
        targets: target ? [target] : [],
        statuses: [st],
        count: 1,
      });
    }
  }

  // If this block contains only reasoning thoughts (no tools yet), show one crisp phase row.
  if (draftPhases.length === 0 && thoughtCount > 0) {
    const preview = items
      .filter((it) => it.kind === 'thought')
      .map((it) => firstThoughtLine(it.text))
      .find(Boolean);
    draftPhases.push({
      key: 'thought',
      kind: 'thought',
      idleLabel: 'Analyze request',
      runningLabel: 'Analyzing request',
      targets: preview ? [preview] : [`${thoughtCount} reasoning ${thoughtCount === 1 ? 'note' : 'notes'}`],
      statuses: [options.isLive ? 'run' : 'ok'],
      count: thoughtCount,
    });
  }

  let phases = draftPhases.map((p, idx) => buildPhaseRow(p, idx));
  if (phases.length > 8) {
    const omitted = phases.slice(3, phases.length - 4);
    const omittedStatus = mergePhaseStatus(omitted.map((p) => p.status));
    phases = [
      ...phases.slice(0, 3),
      {
        id: 'phase-collapsed',
        label: `Complete ${omitted.length} earlier investigation phases`,
        detail: `${omitted.map((p) => p.label).slice(0, 2).join(', ')}…`,
        status: omittedStatus,
      },
      ...phases.slice(-4),
    ];
  }

  let status: 'run' | 'ok' | 'fail' = 'ok';
  if (options.isLive || itemStatuses.includes('run')) {
    status = 'run';
  } else if (itemStatuses.includes('fail')) {
    status = 'fail';
  }

  const lastPhase = phases[phases.length - 1];
  let headline: string;
  if (status === 'fail') {
    headline = 'Execution encountered an error';
  } else if (status === 'run') {
    if (subagentCount > 0 && lastPhase?.label.includes('Delegating')) {
      headline = 'Delegating subagents';
    } else if (lastPhase?.label.startsWith('Running command')) {
      headline = 'Running commands';
    } else if (lastPhase?.label.startsWith('Searching')) {
      headline = 'Searching codebase';
    } else if (toolCount === 0) {
      headline = 'Thinking';
    } else {
      headline = 'Analyzing project';
    }
  } else if (uniqueFiles.size > 0) {
    headline = 'Analyzed project';
  } else if (commandCount > 0) {
    headline = 'Ran commands';
  } else if (subagentCount > 0) {
    headline = 'Completed delegation';
  } else if (toolCount > 0) {
    headline = 'Completed steps';
  } else {
    headline = 'Completed reasoning';
  }

  const approxTokens = totalChars > 0 ? Math.max(1, Math.round(totalChars / 4)) : 0;
  const metricParts: string[] = [];
  if (uniqueFiles.size > 0) {
    metricParts.push(`${uniqueFiles.size} unique ${uniqueFiles.size === 1 ? 'file' : 'files'} inspected`);
  }
  if (commandCount > 0) {
    metricParts.push(`${commandCount} ${commandCount === 1 ? 'command' : 'commands'}`);
  }
  if (metricParts.length === 0) {
    if (toolCount > 0) {
      metricParts.push(`${toolCount} ${toolCount === 1 ? 'tool step' : 'tool steps'}`);
    } else if (thoughtCount > 0) {
      metricParts.push('Reasoning');
    }
  }
  if (approxTokens > 0) {
    metricParts.push(`~${formatTokenCount(approxTokens)} tokens`);
  }

  return {
    status,
    headline,
    uniqueFilesCount: uniqueFiles.size,
    commandCount,
    thoughtCount,
    toolCount,
    subagentCount,
    approxTokens,
    metricsLabel: metricParts.join(' · '),
    phases,
  };
}
