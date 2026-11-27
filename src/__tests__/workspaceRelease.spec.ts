import { describe, expect, it } from 'vitest';
import type { GitHubWorkflowRun, ReleasePlan, ReleaseStep } from '../ipc/types';
import {
  canMark,
  canRun,
  canSkip,
  confirmText,
  isProduction,
  layersOf,
  matchDispatchedRun,
  planDone,
  runStepStatus,
  stepUnlocked,
} from '../utils/workspaceRelease';

function step(repoId: string, layer: number, extra: Partial<ReleaseStep> = {}): ReleaseStep {
  return {
    repoId,
    layer,
    kind: 'dispatch-workflow',
    workflowId: '11',
    workflowName: 'Deploy',
    gitRef: 'main',
    environment: 'staging',
    label: null,
    status: 'pending',
    runId: null,
    runUrl: null,
    note: null,
    startedMs: null,
    updatedMs: 0,
    ...extra,
  };
}

function plan(steps: ReleaseStep[]): ReleasePlan {
  return { id: 'p', groupId: 'g', name: 'R', steps, createdMs: 0, updatedMs: 0 };
}

function run(id: number, extra: Partial<GitHubWorkflowRun> = {}): GitHubWorkflowRun {
  return {
    id,
    name: 'Deploy',
    displayTitle: null,
    status: 'completed',
    conclusion: 'success',
    event: 'workflow_dispatch',
    headBranch: 'main',
    headSha: 'abc',
    runNumber: id,
    htmlUrl: `https://github.com/o/r/actions/runs/${id}`,
    createdAt: '2026-11-27T10:00:00Z',
    updatedAt: '2026-11-27T10:05:00Z',
    ...extra,
  };
}

describe('release gating', () => {
  it('locks later layers until earlier steps succeed or are skipped', () => {
    const p = plan([step('api', 0), step('lib', 0, { kind: 'manual', label: 'x' }), step('web', 1)]);
    expect(stepUnlocked(p, 'api')).toBe(true);
    expect(stepUnlocked(p, 'web')).toBe(false);
    expect(canRun(p, p.steps[0])).toBe(true);
    expect(canRun(p, p.steps[2])).toBe(false);
    // Manual steps are never "run", only marked.
    expect(canRun(p, p.steps[1])).toBe(false);
    expect(canMark(p, p.steps[1])).toBe(true);

    p.steps[0].status = 'succeeded';
    expect(stepUnlocked(p, 'web')).toBe(false);
    p.steps[1].status = 'failed';
    expect(stepUnlocked(p, 'web')).toBe(false);
    p.steps[1].status = 'skipped';
    expect(stepUnlocked(p, 'web')).toBe(true);
    expect(canRun(p, p.steps[2])).toBe(true);
    expect(stepUnlocked(p, 'missing')).toBe(false);
  });

  it('only pending or failed steps run or skip; running dispatch steps can be marked', () => {
    const p = plan([step('api', 0, { status: 'running' })]);
    expect(canRun(p, p.steps[0])).toBe(false);
    expect(canSkip(p.steps[0])).toBe(false);
    expect(canMark(p, p.steps[0])).toBe(true);
    p.steps[0].status = 'failed';
    expect(canRun(p, p.steps[0])).toBe(true);
    expect(canSkip(p.steps[0])).toBe(true);
    p.steps[0].status = 'succeeded';
    expect(canRun(p, p.steps[0])).toBe(false);
    expect(planDone(p)).toBe(true);
  });

  it('groups steps by layer', () => {
    const p = plan([step('a', 0), step('b', 0), step('c', 1)]);
    expect(layersOf(p).map((l) => l.map((s) => s.repoId))).toEqual([['a', 'b'], ['c']]);
  });
});

describe('run read-back', () => {
  const started = Date.parse('2026-11-27T10:00:00Z');

  it('matches the oldest dispatch run of the workflow on the ref after the step started', () => {
    const s = step('api', 0, { status: 'running', startedMs: started });
    const runs = [
      run(5, { createdAt: '2026-11-27T10:03:00Z' }),
      run(4, { createdAt: '2026-11-27T10:01:00Z' }),
      run(3, { createdAt: '2026-11-27T10:01:30Z', event: 'push' }),
      run(2, { createdAt: '2026-11-27T10:00:30Z', headBranch: 'dev' }),
      run(1, { createdAt: '2026-11-27T09:00:00Z' }),
    ];
    expect(matchDispatchedRun(s, runs)?.id).toBe(4);
    expect(matchDispatchedRun({ ...s, runId: 5 }, runs)?.id).toBe(5);
    expect(matchDispatchedRun({ ...s, startedMs: null }, runs)).toBeNull();
    expect(matchDispatchedRun(s, [run(1, { createdAt: '2026-11-27T09:00:00Z' })])).toBeNull();
  });

  it('maps run status to step status', () => {
    expect(runStepStatus({ status: 'in_progress', conclusion: null })).toBe('running');
    expect(runStepStatus({ status: 'completed', conclusion: 'success' })).toBe('succeeded');
    expect(runStepStatus({ status: 'completed', conclusion: 'cancelled' })).toBe('failed');
  });

  it('confirmation names repository, action and target', () => {
    const s = step('api', 0, { environment: 'production' });
    const t = confirmText(s, 'api', 'o/api');
    expect(t).toContain('Deploy');
    expect(t).toContain('o/api');
    expect(t).toContain('main');
    expect(t).toContain('production');
    expect(isProduction(s)).toBe(true);
  });
});
