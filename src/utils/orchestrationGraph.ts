import type { AgentWorkflowConfig } from '../ipc/types';
import { isDelegationToolStep } from './executionTimeline';
import { classifyToolStep, type ToolStepLike } from './turnSummary';
import { activeExecutionStrategyLabel } from './agentWorkflow';

export interface OrchestrationTimelineItem extends ToolStepLike {
  kind: string;
  text?: string;
  diffs?: unknown[];
}

export type OrchestrationStageStatus = 'completed' | 'running' | 'queued';

export interface OrchestrationStageNode {
  id: 'research' | 'implementation' | 'validation';
  title: string;
  subtitle: string;
  status: OrchestrationStageStatus;
  statusLabel: string;
}

export interface OrchestrationSnapshot {
  modeLabel: string;
  strategyLabel: string;
  orchestratorEyebrow: string;
  orchestratorTitle: string;
  orchestratorSubtitle: string;
  stages: OrchestrationStageNode[];
  subagentsCount: number;
  completedCount: number;
  totalStages: number;
  executionTime: string;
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
    default:
      return 'Queued';
  }
}

export function computeOrchestrationSnapshot(input: {
  items: readonly OrchestrationTimelineItem[];
  workflow: AgentWorkflowConfig;
  providerLabel: string;
  isLoading: boolean;
  elapsedLabel: string;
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

  let hasThoughtOrRead = false;
  let readRunning = false;
  let hasEdit = false;
  let editRunning = false;
  let hasCommand = false;
  let hasValidation = false;
  let validationRunning = false;
  let hasAssistant = false;
  let explicitSubagents = 0;

  for (const item of turnItems) {
    if (item.kind === 'thought') {
      hasThoughtOrRead = true;
      continue;
    }
    if (item.kind === 'assistant') {
      if ((item.text ?? '').trim().length > 0) hasAssistant = true;
      continue;
    }
    if (item.kind !== 'tool') continue;

    const running = input.isLoading && isRunningStatus(item.status);
    if (isDelegationToolStep(item)) {
      explicitSubagents += 1;
      hasThoughtOrRead = true;
      if (running) readRunning = true;
    }
    if (item.diffs && item.diffs.length > 0) {
      hasEdit = true;
      if (running) editRunning = true;
      continue;
    }

    const cat = classifyToolStep(item);
    if (cat === 'read' || cat === 'search') {
      hasThoughtOrRead = true;
      if (running) readRunning = true;
    } else if (cat === 'edit') {
      hasEdit = true;
      if (running) editRunning = true;
    } else if (cat === 'command') {
      hasCommand = true;
      if (isValidationCommand(item)) {
        hasValidation = true;
        if (running) validationRunning = true;
      }
    }
  }

  const hasAnyTurnActivity = turnItems.some((it) => it.kind !== 'notice') || input.isLoading;

  let researchStatus: OrchestrationStageStatus = 'queued';
  let implementationStatus: OrchestrationStageStatus = 'queued';
  let validationStatus: OrchestrationStageStatus = 'queued';

  if (hasAnyTurnActivity) {
    if (readRunning || (input.isLoading && !hasEdit && !hasCommand && !hasAssistant)) {
      researchStatus = hasThoughtOrRead && (hasEdit || hasCommand || hasAssistant) ? 'completed' : 'running';
    } else if (hasThoughtOrRead || hasEdit || hasCommand || hasAssistant) {
      researchStatus = 'completed';
    }

    if (editRunning) {
      implementationStatus = 'running';
    } else if (hasEdit) {
      implementationStatus = 'completed';
    } else if (input.isLoading && researchStatus === 'completed' && !hasCommand && !hasAssistant) {
      implementationStatus = 'running';
    }

    if (validationRunning) {
      validationStatus = 'running';
    } else if (hasValidation) {
      validationStatus = 'completed';
    }
  }

  const stages: OrchestrationStageNode[] = [
    {
      id: 'research',
      title: 'Research',
      subtitle: 'Inspect codebase',
      status: researchStatus,
      statusLabel: statusDisplayLabel(researchStatus),
    },
    {
      id: 'implementation',
      title: 'Implementation',
      subtitle: 'Modify source',
      status: implementationStatus,
      statusLabel: statusDisplayLabel(implementationStatus),
    },
    {
      id: 'validation',
      title: 'Validation',
      subtitle: 'Tests & lint',
      status: validationStatus,
      statusLabel: statusDisplayLabel(validationStatus),
    },
  ];

  const completedCount = stages.filter((s) => s.status === 'completed').length;
  // Only report subagents the provider actually dispatched; never infer them from stage count.
  const subagentsCount = explicitSubagents;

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
    completedCount,
    totalStages: stages.length,
    executionTime: input.elapsedLabel,
  };
}
