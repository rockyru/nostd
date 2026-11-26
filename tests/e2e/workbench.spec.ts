import { expect, test } from '@playwright/test';

test.describe('nostd workbench UI', () => {
  test('renders shell, opens Command Palette via keyboard, and closes on Escape', async ({
    page,
  }) => {
    await page.goto('/');
    await expect(page.locator('.wordmark')).toHaveText('nostd.');

    await page.keyboard.press('ControlOrMeta+Shift+P');
    const dialog = page.getByRole('dialog', { name: 'Command Palette' });
    await expect(dialog).toBeVisible();

    await dialog.getByLabel('Filter commands').fill('terminal');
    await expect(dialog.getByRole('option').first()).toContainText('Terminal');

    await page.keyboard.press('Escape');
    await expect(dialog).toBeHidden();
  });
});
