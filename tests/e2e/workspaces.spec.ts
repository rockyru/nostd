import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('multi-repository workspaces', () => {
  test('labels the top switcher Mode and groups repositories under a named workspace', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await expect(page.locator('.mode-label')).toHaveText('Mode');

    // The last opened folder is wrapped in a workspace of its own on first launch.
    const trigger = page.getByTestId('workspace-switcher');
    await expect(trigger).toContainText('demo-repo');
    await trigger.click();
    const panel = page.getByTestId('workspace-panel');
    await expect(panel.getByTestId('workspace-row')).toHaveCount(1);
    await expect(panel.getByTestId('workspace-row')).toContainText('1 repository');
    await expect(panel.getByTestId('repository-row')).toContainText('demo-repo');

    // Create a second workspace; its first repository is picked right away.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    await panel.getByTestId('create-workspace').click();
    await panel.getByTestId('new-workspace-name').fill('PULSE Engineering');
    await panel.getByRole('button', { name: 'Create' }).click();
    await expect(trigger).toContainText('PULSE Engineering');

    // Add a second repository to it.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-web';
    });
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await trigger.click();
    await expect(panel.getByTestId('repository-row')).toHaveText([/pulse-api/, /pulse-web/]);
    await expect(
      panel.getByTestId('workspace-row').filter({ hasText: 'PULSE Engineering' }),
    ).toContainText('2 repositories');

    // Switch back to the first workspace: its repository is reopened.
    await panel.getByTestId('workspace-row').filter({ hasText: 'demo-repo' }).getByRole('menuitem').click();
    await expect(trigger).toContainText('demo-repo');

    expect(tracker.errors).toEqual([]);
  });

  test('shows every repository in the explorer, search and source control', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    // Add a second repository, then focus the first one again.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await trigger.click();
    await panel.getByTestId('repository-row').filter({ hasText: 'demo-repo' }).getByRole('menuitem').click();
    // The unfocused repository still shows its own branch and changes.
    await trigger.click();
    await expect(panel.getByTestId('repository-row').filter({ hasText: 'pulse-api' })).toContainText(
      'develop',
    );
    await expect(panel.getByTestId('repository-row').filter({ hasText: 'pulse-api' })).toContainText(
      '2 changes',
    );
    await page.keyboard.press('Escape');

    // Explorer: one root per repository; the other repository browses read-only.
    const roots = page.getByTestId('explorer-repo-root');
    await expect(roots).toHaveCount(2);
    const apiRoot = roots.filter({ hasText: 'pulse-api' });
    await expect(apiRoot).toContainText('develop · 2 changes');
    await apiRoot.click();
    await page.getByTestId('repo-tree-node').filter({ hasText: 'routes' }).click();
    await expect(page.getByTestId('repo-tree-node').filter({ hasText: 'api.php' })).toBeVisible();

    // Search covers all repositories and labels each match.
    await page.getByRole('button', { name: 'Search', exact: true }).click();
    await expect(page.getByTestId('search-all-repos')).toHaveClass(/active/);
    await page.getByPlaceholder('Search files...').fill('login');
    await page.getByPlaceholder('Search files...').press('Enter');
    await expect(page.locator('.match-row')).toHaveCount(2);
    await expect(page.locator('.match-row .repo-tag')).toHaveText(['demo-repo', 'pulse-api']);

    // Source control lists each repository with its branch and changes.
    await page.getByRole('button', { name: 'Source Control' }).click();
    const repoList = page.getByTestId('git-repo-list');
    await expect(repoList).toContainText('pulse-api');
    await expect(repoList).toContainText('develop · 2 changes');

    expect(tracker.errors).toEqual([]);
  });

  test('explorer creates files and folders from a single New menu', async ({ page }) => {
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    const newBtn = page.getByTestId('explorer-new');
    await newBtn.click();
    await expect(page.getByRole('menuitem', { name: 'File' })).toBeVisible();
    await page.getByRole('menuitem', { name: 'Folder' }).click();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(page.locator('.new-file-input')).toHaveAttribute('placeholder', 'e.g. src/components');

    await newBtn.click();
    await page.getByRole('menuitem', { name: 'File' }).click();
    await expect(page.locator('.new-file-input')).toHaveAttribute('placeholder', 'e.g. src/notes.md');
  });
});
