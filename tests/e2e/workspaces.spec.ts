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
