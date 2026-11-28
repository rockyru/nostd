import type {
  AppErrorPayload,
  ApprovalRecord,
  PlanState,
  StageName,
  StageRun,
  StageState,
  WorkflowGate,
  WorkflowMode,
} from '../ipc/types';

/** Workflow modes (SC-06). Gates are enforced in Rust; these are labels only. */
export const WORKFLOW_MODES: WorkflowMode[] = ['direct', 'plan_first', 'spec_lean', 'spec_full'];

export const WORKFLOW_MODE_LABEL: Record<WorkflowMode, string> = {
  direct: 'Direct',
  plan_first: 'Plan first',
  spec_lean: 'Spec-driven (lean)',
  spec_full: 'Spec-driven (full)',
};

export const WORKFLOW_MODE_HINT: Record<WorkflowMode, string> = {
  direct: 'No extra gate. Existing permission and review policies apply.',
  plan_first: 'A linked plan must be approved before a task run can be started.',
  spec_lean: 'The linked spec and its plan must be approved for the current files.',
  spec_full: 'As lean, and no blocking question may be open.',
};

export function workflowModeLabel(mode: string | null | undefined): string {
  return WORKFLOW_MODE_LABEL[(mode ?? 'direct') as WorkflowMode] ?? WORKFLOW_MODE_LABEL.direct;
}

export function isWorkflowMode(v: unknown): v is WorkflowMode {
  return typeof v === 'string' && (WORKFLOW_MODES as string[]).includes(v);
}

export const PLAN_STATE_LABEL: Record<PlanState, string> = {
  draft: 'Draft',
  analyzing: 'Analyzing',
  awaiting_approval: 'Awaiting approval',
  approved: 'Approved',
  stale: 'Stale',
  superseded: 'Superseded',
};

export const STAGE_LABEL: Record<StageName, string> = {
  specify: 'Specify',
  clarify: 'Clarify',
  plan: 'Plan',
  tasks: 'Tasks',
  analyze: 'Analyze',
  implement: 'Implement',
  validate: 'Validate',
  review: 'Review',
  converge: 'Converge',
};

export const STAGE_STATE_LABEL: Record<StageState, string> = {
  pending: 'Pending',
  running: 'Running',
  completed: 'Completed',
  skipped: 'Skipped',
  failed: 'Failed',
};

/**
 * Text status of one gate. Only an evaluated gate is ever "Met"; a gate
 * that has not been evaluated yet reads "Not checked" (never a pass).
 */
export function gateStatusText(gate: WorkflowGate | null | undefined): 'Met' | 'Not met' | 'Not checked' {
  if (!gate) return 'Not checked';
  return gate.met ? 'Met' : 'Not met';
}

/** Icon glyph paired with the text status (never colour alone). */
export function gateIcon(gate: WorkflowGate | null | undefined): string {
  if (!gate) return '–';
  return gate.met ? '✓' : '✕';
}

/** One-line summary: "2 of 3 gates met", or a direct-mode note. */
export function gatesSummary(mode: WorkflowMode, gates: WorkflowGate[] | null): string {
  if (mode === 'direct') return 'Direct mode adds no gates.';
  if (gates === null) return 'Gates not checked yet.';
  const met = gates.filter((g) => g.met).length;
  return met === gates.length ? 'All gates met.' : `${gates.length - met} of ${gates.length} gates not met.`;
}

export function isGatesUnmet(err: unknown): err is AppErrorPayload & { gates: string[] } {
  return (
    typeof err === 'object' &&
    err !== null &&
    (err as Partial<AppErrorPayload>).code === 'GATES_UNMET' &&
    Array.isArray((err as Partial<AppErrorPayload>).gates)
  );
}

/** Text for a refused run: one unmet gate per line. */
export function gatesErrorText(err: AppErrorPayload & { gates: string[] }): string {
  return ['The task run cannot be started yet. Unmet gates:', ...err.gates.map((g) => `• ${g}`)].join('\n');
}

/** Actual recorded stages, in sequence order. */
export function sortedStages(stages: StageRun[]): StageRun[] {
  return [...stages].sort((a, b) => a.sequence - b.sequence);
}

export function approvalLabel(a: ApprovalRecord): string {
  const what = a.targetKind === 'spec' ? 'Spec' : 'Plan';
  const decision = a.decision === 'approved' ? 'approved' : 'rejected';
  return a.supersededMs ? `${what} ${decision} (superseded)` : `${what} ${decision}`;
}

/** The plan template (`docs/spec-driven.md` §7), bound to the spec revision. */
export function planTemplate(specKey: string, title: string, specHash: string | null): string {
  const rev = specHash ? `${specKey} at spec.md ${specHash.slice(0, 12)}` : specKey;
  return `# Plan: ${title}

## Approved specification revision

${rev}

## Architecture

## Affected repositories

## Data and contracts

## Migration strategy

## Security considerations

## Validation matrix

## Rollout and rollback

## Dependencies and risks
`;
}
