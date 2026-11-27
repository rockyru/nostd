import { describe, expect, it } from 'vitest';
import { dependencyOrder, wouldCreateCycle } from '../utils/repoDependencies';

const n = (workspaceId: string, dependsOn: string[] = []) => ({ workspaceId, dependsOn });

describe('dependencyOrder', () => {
  it('puts dependencies first and keeps position order within a layer', () => {
    const o = dependencyOrder([n('web', ['api']), n('docs'), n('api', ['shared']), n('mobile', ['api']), n('shared')]);
    expect(o?.layers).toEqual([['docs', 'shared'], ['api'], ['web', 'mobile']]);
    expect(o?.order).toEqual(['docs', 'shared', 'api', 'web', 'mobile']);
  });

  it('returns null on a cycle', () => {
    expect(dependencyOrder([n('a', ['b']), n('b', ['a'])])).toBeNull();
  });
});

describe('wouldCreateCycle', () => {
  const repos = [n('web', ['api']), n('api', ['shared']), n('shared')];
  it('flags self and back edges but allows forward ones', () => {
    expect(wouldCreateCycle(repos, 'shared', 'shared')).toBe(true);
    expect(wouldCreateCycle(repos, 'shared', 'web')).toBe(true);
    expect(wouldCreateCycle(repos, 'web', 'shared')).toBe(false);
  });
});
