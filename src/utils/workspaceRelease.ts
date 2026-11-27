import type { GitHubWorkflowRun, ReleasePlan, ReleaseStep, ReleaseStepStatus } from '../ipc/types';

/** Mirrors the backend gate: a step acts only once every earlier layer succeeded or was skipped. */
export function stepUnlocked(plan: ReleasePlan, repoId: string): boolean {
  const step = plan.steps.find((s) => s.repoId === repoId);
  if (!step) return false;
  return plan.steps
    .filter((s) => s.layer < step.layer)
    .every((s) => s.status === 'succeeded' || s.status === 'skipped');
}

/** A dispatch step may be run (after confirmation) when pending/failed and unlocked. */
export function canRun(plan: ReleasePlan, step: ReleaseStep): boolean {
  return (
    step.kind === 'dispatch-workflow' &&
    (step.status === 'pending' || step.status === 'failed') &&
    stepUnlocked(plan, step.repoId)
  );
}

/** Manual steps are marked done/failed by the user once unlocked. */
export function canMark(plan: ReleasePlan, step: ReleaseStep): boolean {
  if (step.status === 'running') return true;
  return (
    step.kind === 'manual' &&
    (step.status === 'pending' || step.status === 'failed') &&
    stepUnlocked(plan, step.repoId)
  );
}

export function canSkip(step: ReleaseStep): boolean {
  return step.status === 'pending' || step.status === 'failed';
}

/** Steps grouped by layer, in order. */
export function layersOf(plan: ReleasePlan): ReleaseStep[][] {
  const out: ReleaseStep[][] = [];
  for (const s of plan.steps) (out[s.layer] ??= []).push(s);
  return out.filter(Boolean);
}

export function planDone(plan: ReleasePlan): boolean {
  return plan.steps.every((s) => s.status === 'succeeded' || s.status === 'skipped');
}

/** Tolerated clock skew between this machine and GitHub when matching runs. */
const SKEW_MS = 2 * 60_000;

/**
 * Finds the workflow run a dispatched step started: a `workflow_dispatch` run
 * of the same workflow (by name) on the same ref, created after the step
 * started. Runs list newest first; the oldest qualifying run is ours.
 */
export function matchDispatchedRun(
  step: ReleaseStep,
  runs: GitHubWorkflowRun[],
): GitHubWorkflowRun | null {
  if (step.kind !== 'dispatch-workflow' || step.startedMs == null) return null;
  if (step.runId != null) return runs.find((r) => r.id === step.runId) ?? null;
  const candidates = runs.filter(
    (r) =>
      r.event === 'workflow_dispatch' &&
      (!step.workflowName || r.name === step.workflowName) &&
      (!step.gitRef || r.headBranch === step.gitRef) &&
      Date.parse(r.createdAt) >= (step.startedMs ?? 0) - SKEW_MS,
  );
  if (candidates.length === 0) return null;
  return candidates.reduce((a, b) => (Date.parse(a.createdAt) <= Date.parse(b.createdAt) ? a : b));
}

/** Step status implied by a run read back from GitHub. */
export function runStepStatus(run: Pick<GitHubWorkflowRun, 'status' | 'conclusion'>): ReleaseStepStatus {
  if (run.status !== 'completed') return 'running';
  return run.conclusion === 'success' ? 'succeeded' : 'failed';
}

/** Text of the per-step confirmation: names the repository, action and target. */
export function confirmText(step: ReleaseStep, repoName: string, slug: string | null): string {
  const wf = step.workflowName || `workflow ${step.workflowId}`;
  return `Dispatch "${wf}" in ${repoName}${slug ? ` (${slug})` : ''} on ref ${step.gitRef} to environment ${step.environment}?`;
}

export function isProduction(step: ReleaseStep): boolean {
  return (step.environment ?? '').trim().toLowerCase() === 'production';
}
