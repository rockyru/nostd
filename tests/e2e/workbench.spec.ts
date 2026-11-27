import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('nostd workbench UI', () => {
  test('renders shell, opens Command Palette via keyboard, and closes on Escape', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: false });

    await page.goto('/');
    await expect(page.locator('.wordmark')).toHaveText('nostd.');

    await page.keyboard.press('ControlOrMeta+Shift+P');
    const dialog = page.getByRole('dialog', { name: 'Command Palette' });
    await expect(dialog).toBeVisible();

    await dialog.getByLabel('Filter commands').fill('terminal');
    await expect(dialog.getByRole('option').first()).toContainText('Terminal');

    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
    tracker.assertClean();
  });

  test('toggles dark and light theme via topbar switch', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true, theme: 'dark' });

    await page.goto('/');
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');

    const themeSwitch = page.getByRole('switch', { name: 'Light theme' });
    await themeSwitch.click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'light');
    await expect(themeSwitch).toHaveAttribute('aria-checked', 'true');

    await themeSwitch.click();
    await expect(page.locator('html')).toHaveAttribute('data-theme', 'dark');
    tracker.assertClean();
  });
});
