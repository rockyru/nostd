import { describe, expect, it } from 'vitest';
import type { ResolvedRepo, TemplateRepo } from '../ipc/types';
import { commonParent, importSummary, statusLabel, templateLocations } from '../utils/workspacePortable';

const resolved = (id: string, status: ResolvedRepo['status'], dependsOn: string[] = []): ResolvedRepo => ({
  id,
  name: id,
  path: id,
  role: null,
  defaultBranch: null,
  dependsOn,
  status,
  resolvedPath: status === 'found' ? `/w/${id}` : null,
});

describe('commonParent', () => {
  it('finds the deepest shared folder', () => {
    expect(commonParent(['/w/code/api', '/w/code/apps/web'])).toBe('/w/code');
    expect(commonParent(['/w/code/api/', '/w/code/api-v2'])).toBe('/w/code');
  });
  it('suggests the holding folder for one repository', () => {
    expect(commonParent(['/w/code/api'])).toBe('/w/code');
  });
  it('falls back to the root or null', () => {
    expect(commonParent(['/x/a', '/y/b'])).toBe('/');
    expect(commonParent([])).toBeNull();
  });
});

describe('importSummary', () => {
  it('counts found/missing and lists dependencies that will be dropped', () => {
    const s = importSummary([
      resolved('api', 'found'),
      resolved('docs', 'missing'),
      resolved('web', 'found', ['api', 'docs']),
      resolved('cfg', 'not-a-folder', ['api']),
    ]);
    expect(s.found).toBe(2);
    expect(s.missing).toBe(2);
    expect(s.droppedDependencies).toEqual(['web → docs']);
  });
  it('labels statuses', () => {
    expect(statusLabel('found')).toBe('Found');
    expect(statusLabel('missing')).toBe('Missing');
    expect(statusLabel('not-a-folder')).toBe('Not a folder');
  });
});

describe('templateLocations', () => {
  it('keeps template order and skips unlocated repositories', () => {
    const repos: TemplateRepo[] = ['api', 'web', 'docs'].map((id) => ({
      id,
      name: id,
      role: null,
      defaultBranch: null,
      dependsOn: [],
    }));
    expect(templateLocations(repos, { docs: '/d', api: '/a' })).toEqual([
      { id: 'api', path: '/a' },
      { id: 'docs', path: '/d' },
    ]);
  });
});
