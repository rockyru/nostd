import { describe, expect, it } from 'vitest';
import { repoForPath } from '../utils/repoScope';

const repo = (name: string, canonicalPath: string) => ({
  workspaceId: `w-${name}`,
  name,
  canonicalPath,
  role: null,
  defaultBranch: null,
  dependsOn: [],
});

describe('repoForPath', () => {
  const repos = [
    repo('pulse-api', '/src/pulse-api'),
    repo('pulse-web', '/src/pulse-web'),
    repo('ui', '/src/pulse-web/packages/ui'),
  ];

  it('matches the repository folder, files inside it, and its sibling agent worktrees', () => {
    expect(repoForPath(repos, '/src/pulse-api')?.name).toBe('pulse-api');
    expect(repoForPath(repos, '/src/pulse-api/app/Http')?.name).toBe('pulse-api');
    expect(repoForPath(repos, '/src/pulse-api-wt-nostd-agent-1a2b3c4d')?.name).toBe('pulse-api');
  });

  it('prefers the innermost repository and ignores lookalike folders', () => {
    expect(repoForPath(repos, '/src/pulse-web/packages/ui/src')?.name).toBe('ui');
    expect(repoForPath(repos, '/src/pulse-api2')).toBeNull();
    expect(repoForPath(repos, '/elsewhere')).toBeNull();
    expect(repoForPath(repos, undefined)).toBeNull();
  });
});
