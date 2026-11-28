import type {
  AgentApprovalMode,
  AgentProviderId,
  AgentSessionState,
  AgentWorkflowConfig,
} from '../ipc/types';
import { workflowPreset, type CanonicalExecutionStrategyId } from './agentWorkflow';

/** The composer's top status line. Hidden when idle with nothing queued. */
export interface ExecutionStatus {
  visible: boolean;
  tone: 'run' | 'warn' | 'danger' | 'idle';
  label: string;
}

export function composerExecutionStatus(input: {
  hasPendingApproval?: boolean;
  sessionState?: AgentSessionState | null;
  loading: boolean;
  statusLabel?: string;
  queuedCount: number;
}): ExecutionStatus {
  if (input.hasPendingApproval || input.sessionState === 'awaiting-approval') {
    return { visible: true, tone: 'warn', label: 'Awaiting approval' };
  }
  if (input.loading || input.sessionState === 'running') {
    return { visible: true, tone: 'run', label: input.statusLabel || 'Agent running' };
  }
  if (input.sessionState === 'auth-required') {
    return { visible: true, tone: 'warn', label: 'Sign-in required' };
  }
  if (input.sessionState === 'failed') {
    return { visible: true, tone: 'danger', label: 'Agent error' };
  }
  if (input.queuedCount > 0) {
    return { visible: true, tone: 'idle', label: 'Ready' };
  }
  return { visible: false, tone: 'idle', label: 'Ready' };
}

export interface PermissionModeMeta {
  value: AgentApprovalMode;
  label: string;
  description: string;
  /** Grants unrestricted tool use: shown in amber, never as a success colour. */
  elevated: boolean;
}

export const PERMISSION_MODES: readonly PermissionModeMeta[] = [
  {
    value: 'ask',
    label: 'Ask for approval',
    description: 'The agent asks you before actions that need approval.',
    elevated: false,
  },
  {
    value: 'auto',
    label: 'Auto-approve',
    description: 'Every tool request is approved without asking.',
    elevated: true,
  },
];

export function permissionModeMeta(mode: AgentApprovalMode): PermissionModeMeta {
  return PERMISSION_MODES.find((m) => m.value === mode) ?? PERMISSION_MODES[0];
}

export interface EffortOption {
  value: string;
  label: string;
}

const CLAUDE_EFFORTS = ['low', 'medium', 'high', 'xhigh', 'max'];

function capitalize(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}

/**
 * Reasoning efforts the provider accepts, with "default" first. Empty when
 * the provider has no effort setting (the control is hidden).
 */
export function effortOptionsFor(
  provider: AgentProviderId | null | undefined,
  codexEfforts: readonly string[] | undefined,
  adaptive: boolean,
): EffortOption[] {
  let values: readonly string[];
  if (provider === 'claude-terminal') values = CLAUDE_EFFORTS;
  else if (provider === 'codex' && codexEfforts && codexEfforts.length > 0) values = codexEfforts;
  else return [];
  return [
    { value: 'default', label: adaptive ? 'Auto (scales with the prompt)' : 'Default' },
    ...values.map((v) => ({ value: v, label: v === 'xhigh' ? 'XHigh' : capitalize(v) })),
  ];
}

/** Strategy shown as selected; 'custom' (from Settings) selects no card. */
export function selectedStrategyId(cfg: AgentWorkflowConfig): CanonicalExecutionStrategyId | 'custom' {
  if (!cfg.enabled || cfg.profile === 'manual') return 'manual';
  switch (cfg.profile) {
    case 'performance':
    case 'balanced':
    case 'economy':
    case 'precision':
    case 'custom':
      return cfg.profile;
    default:
      return 'balanced';
  }
}

/** What the Execution settings dialog holds until you apply it. */
export interface ExecutionDraft {
  profileId: string | null;
  strategy: CanonicalExecutionStrategyId | 'custom';
  effort: string | null;
  subagentHints: boolean | null;
  autoFix: boolean | null;
  autoFixRounds: number | null;
}

export interface ExecutionChanges {
  profileId?: string;
  /** The whole workflow config to save (strategy and subagent hints). */
  workflow?: AgentWorkflowConfig;
  effort?: string;
  autoFix?: { enabled: boolean; rounds: number };
}

/**
 * The workflow config the draft asks for, or null when it matches what is in
 * effect. Picking a strategy applies its preset; turning subagent hints away
 * from the preset's value makes it Custom (as in Settings → AI workflow).
 */
export function nextWorkflowConfig(
  current: AgentWorkflowConfig,
  draft: Pick<ExecutionDraft, 'strategy' | 'subagentHints'>,
): AgentWorkflowConfig | null {
  const currentStrategy = selectedStrategyId(current);
  let next =
    draft.strategy !== 'custom' && draft.strategy !== currentStrategy ? workflowPreset(draft.strategy) : current;
  if (
    draft.subagentHints !== null &&
    next.enabled &&
    draft.subagentHints !== next.claudeSubagentHints
  ) {
    next = { ...next, claudeSubagentHints: draft.subagentHints, profile: 'custom' };
  }
  return next === current ? null : next;
}

/**
 * The settings that differ between what is in effect and the draft. Only
 * these are applied, so opening and applying the dialog unchanged never
 * replaces a Custom strategy from Settings with a preset.
 */
export function executionChanges(
  current: ExecutionDraft,
  draft: ExecutionDraft,
  workflow: AgentWorkflowConfig,
): ExecutionChanges {
  const out: ExecutionChanges = {};
  if (draft.profileId !== null && draft.profileId !== current.profileId) out.profileId = draft.profileId;
  const wf = nextWorkflowConfig(workflow, draft);
  if (wf) out.workflow = wf;
  if (draft.effort !== null && draft.effort !== current.effort) out.effort = draft.effort;
  if (
    draft.autoFix !== null &&
    (draft.autoFix !== current.autoFix || draft.autoFixRounds !== current.autoFixRounds)
  ) {
    out.autoFix = { enabled: draft.autoFix, rounds: draft.autoFixRounds ?? current.autoFixRounds ?? 2 };
  }
  return out;
}

export function hasExecutionChanges(c: ExecutionChanges): boolean {
  return Object.keys(c).length > 0;
}

export function queuedLabel(count: number): string {
  return `${count} queued`;
}

export interface SlashCommandOption {
  cmd: string;
  label: string;
  prompt?: string;
  native?: boolean;
}

export interface AiOptionItem {
  id: string;
  provider: AgentProviderId;
  model: string;
  label: string;
  group: string;
}
