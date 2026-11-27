import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('ops workspace and settings panel', () => {
  test('renders Ops overview & PR inspector, plus Settings AI Providers & runtime cards', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });

    await page.goto('/');

    // Switch to Ops mode
    await page.getByRole('tab', { name: 'Ops' }).click();
    await expect(page.locator('.ops-head h2')).toHaveText('Operations');
    await expect(page.locator('.overview .tile', { hasText: 'Open pull requests' })).toContainText('1');
    await expect(page.locator('.overview .tile', { hasText: 'CI health' })).toContainText('100%');

    // Open Pull requests module and inspect PR #42
    await page.locator('.ops-sidebar, aside[aria-label="Operations navigation"]').getByRole('button', { name: /Pull requests/ }).click();
    const prRow = page.getByRole('option', { name: /verify pull request inspector/ });
    await expect(prRow).toBeVisible();
    await prRow.click();

    const inspector = page.getByRole('complementary', { name: 'Pull request details' });
    await expect(inspector).toBeVisible();
    await expect(inspector).toContainText('Pull request #42');
    await inspector.getByRole('button', { name: /Review changed files/ }).click();
    await expect(inspector).toContainText('src/App.vue');

    // Open Settings sidebar and verify Appearance, AI Providers, Runtime Budget, Extensions
    await page.getByRole('button', { name: 'Settings' }).click();
    await expect(page.locator('.panel-header', { hasText: 'SETTINGS' })).toBeVisible();
    await expect(page.getByText('APPEARANCE')).toBeVisible();

    const aiWorkflow = page.getByRole('region', { name: 'AI Workflow' });
    await expect(aiWorkflow).toBeVisible();
    await expect(aiWorkflow.locator('.badge')).toHaveText('Active');
    await aiWorkflow.getByLabel('Workflow preset').selectOption('max-savings');
    await expect(aiWorkflow.getByLabel('Max HTTP history messages')).toHaveValue('12');
    await expect(aiWorkflow.getByLabel('Suggest compact threshold percent')).toHaveValue('60');

    const aiProviders = page.getByRole('region', { name: 'AI Providers' });
    await expect(aiProviders).toBeVisible();
    await expect(aiProviders).toContainText('Reachable · 1 model');
    await expect(aiProviders).toContainText('Opt-in metered API billing');
    await expect(aiProviders).toContainText('Keychain');

    await expect(page.getByText('RUNTIME BUDGET & LSP')).toBeVisible();
    await expect(page.getByText('EXTENSIONS (CAPABILITY-SCOPED)')).toBeVisible();

    tracker.assertClean();
  });
});
