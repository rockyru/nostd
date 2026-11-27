import { describe, expect, it } from 'vitest';
import { aggregateWorkspaceReview, integrationReviewPrompt } from '../utils/workspaceReview';

const repo = (repoId: string, layer: number, sessionId: string | null = `s-${repoId}`) => ({
  repoId,
  layer,
  status: 'done' as const,
  sessionId,
});
const names = { api: 'api', web: 'web', docs: 'docs', lib: 'lib' };

describe('aggregateWorkspaceReview', () => {
  it('groups by layer then dependency order with per-repo and combined totals', () => {
    const review = aggregateWorkspaceReview(
      [repo('web', 1), repo('docs', 0), repo('api', 0), repo('lib', 2, null)],
      ['api', 'docs', 'web', 'lib'],
      names,
      {
        api: {
          branch: 'nostd/api',
          files: [
            { path: 'a.ts', additions: 3, deletions: 1 },
            { path: 'b.ts', additions: 2, deletions: 0 },
          ],
        },
        docs: { branch: null, files: [] },
        web: { error: 'Path escapes workspace' },
      },
    );
    expect(review.rows.map((r) => [r.repoId, r.state])).toEqual([
      ['api', 'ready'],
      ['docs', 'noChanges'],
      ['web', 'error'],
      ['lib', 'noSession'],
    ]);
    expect(review.rows[0]).toMatchObject({ additions: 5, deletions: 1, branch: 'nostd/api' });
    expect(review.rows[2].error).toBe('Path escapes workspace');
    expect(review.rows.every((r) => r.validation.kind === 'none')).toBe(true);
    expect(review).toMatchObject({ fileCount: 2, additions: 5, deletions: 1 });
  });

  it('keeps repositories missing from the order and names removed ones', () => {
    const review = aggregateWorkspaceReview([repo('gone', 0), repo('api', 0)], ['api'], names, {});
    expect(review.rows.map((r) => r.name)).toEqual(['api', 'Removed repository']);
    expect(review.fileCount).toBe(0);
  });
});

describe('integrationReviewPrompt', () => {
  it('is read-only and lists the combined diffstat per repository', () => {
    const review = aggregateWorkspaceReview([repo('api', 0), repo('web', 1)], ['api', 'web'], names, {
      api: { branch: 'nostd/api', files: [{ path: 'user.ts', additions: 4, deletions: 2 }] },
      web: { branch: null, files: [] },
    });
    const prompt = integrationReviewPrompt('rename userId', review);
    expect(prompt).toMatch(/^READ-ONLY CROSS-REPOSITORY INTEGRATION REVIEW\. Do not edit/);
    expect(prompt).toContain('Shared task:\nrename userId');
    expect(prompt).toContain('1 files, +4 -2');
    expect(prompt).toContain('## api (branch nostd/api)\nuser.ts +4 -2');
    expect(prompt).toContain('## web\n(no changes)');
    expect(prompt.indexOf('## api')).toBeLessThan(prompt.indexOf('## web'));
  });
});
