import type { AgentWorkflowConfig } from '../ipc/types';
import { isDelegationToolStep } from './executionTimeline';
import { classifyToolStep, type ToolStepLike } from './turnSummary';
import { activeExecutionStrategyLabel } from './agentWorkflow';
import { lifecycleMeta, type ReviewLifecycle } from './reviewLifecycle';

export interface OrchestrationTimelineItem extends ToolStepLike {
  kind: string;
  text?: string;
  diffs?: unknown[];
}

export type OrchestrationStageStatus = 'completed' | 'running' | 'queued' | 'attention' | 'failed';

export interface OrchestrationStageNode {
  id: 'research' | 'implementation' | 'validation' | 'review';
  title: string;
  subtitle: string;
  status: OrchestrationStageStatus;
  statusLabel: string;
}

/** The tool step running now, when the provider reported one. */
export interface OrchestrationCurrentActivity {
  title: string;
  stage: OrchestrationStageNode['id'] | null;
}

/** A delegation the provider actually reported (not inferred from stages). */
export interface OrchestrationSubagent {
  id: string;
  title: string;
  status: OrchestrationStageStatus | 'failed';
  statusLabel: string;
}

export interface OrchestrationActivity {
  running: number;
  completed: number;
  queued: number;
  /** True when the current turn has any observed activity. */
  active: boolean;
}

export interface OrchestrationSnapshot {
  modeLabel: string;
  strategyLabel: string;
  orchestratorEyebrow: string;
  orchestratorTitle: string;
  orchestratorSubtitle: string;
  stages: OrchestrationStageNode[];
  subagentsCount: number;
  subagents: OrchestrationSubagent[];
  activity: OrchestrationActivity;
  completedCount: number;
  totalStages: number;
  executionTime: string;
  /**
   * 'overlapping' when several stages ran at the same time, so the UI must
   * not present them as a sequence.
   */
  ordering: 'sequential' | 'overlapping';
  /** A later stage ran while an earlier one was never observed. */
  skippedStages: boolean;
  currentActivity: OrchestrationCurrentActivity | null;
}

const RUNNING = new Set(['in_progress', 'running', 'started', 'executing', 'pending', 'queued', 'waiting']);

function isRunningStatus(status?: string): boolean {
  return RUNNING.has((status ?? '').toLowerCase());
}

const VALIDATION_RE =
  /\b(test|tests|vitest|jest|mocha|pytest|playwright|cypress|lint|eslint|clippy|typecheck|tsc|vue-tsc|check|ci:local|fmt|prettier|ruff|mypy|rspec|ctest)\b/;

function stringField(obj: unknown, key: string): string {
  if (!obj || typeof obj !== 'object') return '';
  const v = (obj as Record<string, unknown>)[key];
  return typeof v === 'string' ? v : '';
}

/** True when a command step looks like it runs tests, lint, typecheck or format checks. */
export function isValidationCommand(step: ToolStepLike): boolean {
  const raw = step.raw as Record<string, unknown> | undefined;
  const parts = [
    step.title ?? '',
    stringField(raw, 'command'),
    stringField(raw?.rawInput, 'command'),
    stringField(raw?.input, 'command'),
  ];
  return VALIDATION_RE.test(parts.join(' ').toLowerCase());
}

function statusDisplayLabel(status: OrchestrationStageStatus): string {
  switch (status) {
    case 'completed':
      return 'Completed';
    case 'running':
      return 'Running';
    case 'attention':
      return 'Needs attention';
    case 'failed':
      return 'Failed';
    default:
      return 'Not observed';
  }
}

// Each line states only what was observed in the turn's tool activity.
const STAGE_SUBTITLES: Record<
  Exclude<OrchestrationStageNode['id'], 'review'>,
  Record<'completed' | 'running' | 'queued', string>
> = {
  research: {
    completed: 'Files read or searched',
    running: 'Reading files',
    queued: 'No file reads observed',
  },
  implementation: {
    completed: 'Files edited',
    running: 'Editing files',
    queued: 'No edits observed',
  },
  validation: {
    completed: 'Tests, lint or build ran',
    running: 'Running tests, lint or build',
    queued: 'No tests, lint or build observed',
  },
};

function inferredStage(
  id: Exclude<OrchestrationStageNode['id'], 'review'>,
  title: string,
  status: 'completed' | 'running' | 'queued',
): OrchestrationStageNode {
  return { id, title, subtitle: STAGE_SUBTITLES[id][status], status, statusLabel: statusDisplayLabel(status) };
}

/** Independent review stage, from the review lifecycle (not inferred). */
function reviewStage(state: ReviewLifecycle): OrchestrationStageNode {
  const meta = lifecycleMeta(state, null);
  const status: OrchestrationStageStatus =
    state === 'reviewing'
      ? 'running'
      : state === 'readyForApproval' || state === 'committed'
        ? 'completed'
        : state === 'changesRequested' || state === 'outdated'
          ? 'attention'
          : state === 'failed'
            ? 'failed'
            : 'queued';
  return {
    id: 'review',
    title: 'Independent review',
    subtitle: state === 'notReviewed' ? 'Not reviewed yet' : meta.description,
    status,
    statusLabel: state === 'notReviewed' ? 'Not reviewed' : meta.title,
  };
}

const FAILED = new Set(['failed', 'error', 'errored', 'cancelled', 'canceled']);

function toSubagent(item: OrchestrationTimelineItem, running: boolean): OrchestrationSubagent {
  const raw = (item.status ?? '').toLowerCase();
  const status: OrchestrationSubagent['status'] = running
    ? 'running'
    : FAILED.has(raw)
      ? 'failed'
      : 'completed';
  const title = (item.title ?? '').trim() || 'Delegated task';
  return {
    id: item.id,
    title,
    status,
    statusLabel: status === 'failed' ? 'Failed' : statusDisplayLabel(status),
  };
}

/** "1 running · 1 completed · 1 queued" — omits zero buckets except when everything is zero. */
export function formatActivitySummary(activity: OrchestrationActivity): string {
  const parts: string[] = [];
  if (activity.running) parts.push(`${activity.running} running`);
  if (activity.completed) parts.push(`${activity.completed} completed`);
  if (activity.queued) parts.push(`${activity.queued} not observed`);
  return parts.join(' · ') || 'Idle';
}

export function computeOrchestrationSnapshot(input: {
  items: readonly OrchestrationTimelineItem[];
  workflow: AgentWorkflowConfig;
  providerLabel: string;
  isLoading: boolean;
  elapsedLabel: string;
  /** Review lifecycle of this session; adds the Independent review stage. */
  review?: ReviewLifecycle | null;
}): OrchestrationSnapshot {
  // Slice the active/latest turn (after the last user message).
  let start = 0;
  for (let i = input.items.length - 1; i >= 0; i -= 1) {
    if (input.items[i].kind === 'user') {
      start = i + 1;
      break;
    }
  }
  const turnItems = input.items.slice(start);
  const strategyLabel = activeExecutionStrategyLabel(input.workflow);
  const orchestrated = input.workflow.enabled && input.workflow.profile !== 'manual';

  /** A read or search actually ran (reasoning alone is not research evidence). */
  let hasRead = false;
  let readRunning = false;
  let hasEdit = false;
  let editRunning = false;
  let hasValidation = false;
  let validationRunning = false;
  const subagents: OrchestrationSubagent[] = [];
  let currentActivity: OrchestrationCurrentActivity | null = null;

  for (const item of turnItems) {
    if (item.kind !== 'tool') continue;

    const running = input.isLoading && isRunningStatus(item.status);
    if (running && (item.title ?? '').trim()) {
      currentActivity = { title: (item.title ?? '').trim(), stage: null };
    }
    // Delegations are listed as subagents; what a subagent did is not used
    // as evidence for any inferred stage.
    if (isDelegationToolStep(item)) {
      subagents.push(toSubagent(item, running));
      continue;
    }
    if (item.diffs && item.diffs.length > 0) {
      hasEdit = true;
      if (running) {
        editRunning = true;
        if (currentActivity) currentActivity.stage = 'implementation';
      }
      continue;
    }

    const cat = classifyToolStep(item);
    if (cat === 'read' || cat === 'search') {
      hasRead = true;
      if (running) {
        readRunning = true;
        if (currentActivity) currentActivity.stage = 'research';
      }
    } else if (cat === 'edit') {
      hasEdit = true;
      if (running) {
        editRunning = true;
        if (currentActivity) currentActivity.stage = 'implementation';
      }
    } else if (cat === 'command') {
      if (isValidationCommand(item)) {
        hasValidation = true;
        if (running) {
          validationRunning = true;
          if (currentActivity) currentActivity.stage = 'validation';
        }
      }
    }
  }

  const hasAnyTurnActivity = turnItems.some((it) => it.kind !== 'notice') || input.isLoading;

  let researchStatus: OrchestrationStageStatus = 'queued';
  let implementationStatus: OrchestrationStageStatus = 'queued';
  let validationStatus: OrchestrationStageStatus = 'queued';

  // Evidence only: a stage is running or completed when a matching tool step
  // is running or ran; otherwise it was not observed.
  if (hasAnyTurnActivity) {
    researchStatus = readRunning ? 'running' : hasRead ? 'completed' : 'queued';
    implementationStatus = editRunning ? 'running' : hasEdit ? 'completed' : 'queued';
    validationStatus = validationRunning ? 'running' : hasValidation ? 'completed' : 'queued';
  }

  const inferred: OrchestrationStageNode[] = [
    inferredStage('research', 'Research', researchStatus),
    inferredStage('implementation', 'Implementation', implementationStatus),
    inferredStage('validation', 'Validation', validationStatus),
  ];
  const stages: OrchestrationStageNode[] = input.review
    ? [...inferred, reviewStage(input.review)]
    : inferred;

  // Parallel work: several inferred stages running at once.
  const runningInferred = inferred.filter((st) => st.status === 'running').length;
  const ordering: OrchestrationSnapshot['ordering'] = runningInferred > 1 ? 'overlapping' : 'sequential';
  // A later stage ran while an earlier one was never observed (e.g. tests with no edits).
  const skippedStages = inferred.some(
    (st, i) => st.status === 'queued' && inferred.slice(i + 1).some((later) => later.status !== 'queued'),
  );

  const completedCount = stages.filter((s) => s.status === 'completed').length;
  // Only report subagents the provider actually dispatched; never infer them from stage count.
  const subagentsCount = subagents.length;
  const activity: OrchestrationActivity = {
    running: stages.filter((s) => s.status === 'running').length,
    completed: completedCount,
    queued: stages.filter((s) => s.status === 'queued').length,
    active: hasAnyTurnActivity,
  };

  return {
    modeLabel: !orchestrated ? 'Manual mode' : hasAnyTurnActivity ? 'Live workflow' : 'Active policy',
    strategyLabel,
    orchestratorEyebrow: orchestrated ? 'ORCHESTRATOR' : 'DIRECT SESSION',
    orchestratorTitle: input.providerLabel,
    orchestratorSubtitle: orchestrated
      ? `Planning & decision making · ${strategyLabel}`
      : 'Single-pass direct session',
    stages,
    subagentsCount,
    subagents,
    activity,
    completedCount,
    ordering,
    skippedStages,
    currentActivity: input.isLoading ? currentActivity : null,
    totalStages: stages.length,
    executionTime: input.elapsedLabel,
  };
}
