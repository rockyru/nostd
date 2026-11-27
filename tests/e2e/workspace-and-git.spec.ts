import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('workspace explorer and source control', () => {
  test('opens workspace files into editor tabs and displays git status/worktree chips', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });

    await page.goto('/');
    await expect(page.locator('.explorer .ws-name')).toHaveText('demo-repo');
    await expect(page.locator('.tree-row', { hasText: 'README.md' })).toBeVisible();

    // Open README.md from Explorer into central tabstrip
    await page.locator('.tree-row', { hasText: 'README.md' }).click();
    await expect(page.locator('.tabstrip .tab.active .tab-name')).toHaveText('README.md');

    // Switch to Source Control panel and verify filled status/worktree chips
    await page.getByRole('button', { name: 'Source Control' }).click();
    await expect(page.locator('.branch-name')).toHaveText('feat/e2e-demo');
    await expect(page.locator('.chip.warn', { hasText: 'Dirty · 2' })).toBeVisible();
    await expect(page.locator('.chip.mono', { hasText: 'a1b2c3d' })).toBeVisible();
    await expect(page.locator('.chip.mono', { hasText: '↑2' })).toBeVisible();
    await expect(page.locator('.chip.accent')).toHaveText('Current');
    await expect(page.locator('.wt-card .chip', { hasText: 'Main' })).toBeVisible();
    await expect(page.locator('.status-chip').first()).toHaveText('M');

    tracker.assertClean();
  });
});
