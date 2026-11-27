import { describe, expect, it } from 'vitest';
import { planLayers, repoTaskPrompt, scheduleLayers } from '../utils/workspaceTask';

const r = (repoId: string, layer: number, status: 'pending' | 'running' | 'done' | 'failed') => ({
  repoId,
  layer,
  status,
});

describe('planLayers', () => {
  it('keeps transitive layering through unselected repositories', () => {
    const order = { order: ['api', 'web', 'docs'], layers: [['api'], ['web'], ['docs']] };
    expect(planLayers(order, ['docs', 'api'])).toEqual([['api'], ['docs']]);
    expect(planLayers(order, [])).toEqual([]);
  });
});

describe('scheduleLayers', () => {
  it('starts only the first layer initially', () => {
    const s = scheduleLayers([r('a', 0, 'pending'), r('b', 0, 'pending'), r('c', 1, 'pending')], -1);
    expect(s).toEqual({ startable: ['a', 'b'], blockedLayer: 1, finished: false });
  });

  it('holds the next layer while any earlier session is still running', () => {
    const s = scheduleLayers([r('a', 0, 'done'), r('b', 0, 'running'), r('c', 1, 'pending')], -1);
    expect(s.startable).toEqual([]);
    expect(s.blockedLayer).toBe(1);
  });

  it('opens the next layer once every earlier repository is done', () => {
    const s = scheduleLayers(
      [r('a', 0, 'done'), r('b', 0, 'done'), r('c', 1, 'pending'), r('d', 2, 'pending')],
      -1,
    );
    expect(s.startable).toEqual(['c']);
    expect(s.blockedLayer).toBe(2);
  });

  it('a failure blocks later layers until released', () => {
    const repos = [r('a', 0, 'failed'), r('c', 1, 'pending'), r('d', 2, 'pending')];
    expect(scheduleLayers(repos, -1).startable).toEqual([]);
    expect(scheduleLayers(repos, 1)).toEqual({ startable: ['c'], blockedLayer: 2, finished: false });
  });

  it('reports finished when all are done or failed', () => {
    expect(scheduleLayers([r('a', 0, 'done'), r('b', 1, 'failed')], -1).finished).toBe(true);
  });
});

describe('repoTaskPrompt', () => {
  it('names the repository, role, dependencies and dependents', () => {
    const repos = [
      { workspaceId: 'api', name: 'pulse-api', role: 'backend', dependsOn: [] },
      { workspaceId: 'web', name: 'pulse-web', role: null, dependsOn: ['api'] },
    ];
    const p = repoTaskPrompt('Add a field', repos[0], repos, 'PULSE');
    expect(p).toContain('Your repository: pulse-api (role: backend)');
    expect(p).toContain('It depends on: none. Repositories that depend on it: pulse-web.');
    expect(p.endsWith('Shared task:\nAdd a field')).toBe(true);
    expect(repoTaskPrompt('x', repos[1], repos, 'PULSE')).toContain('It depends on: pulse-api.');
  });
});
