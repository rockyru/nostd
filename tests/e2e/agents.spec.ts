import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('agents workspace and provider picker', () => {
  test('shows Subs/Local/API provider badges, sends prompt, and stops slow reply in place', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });

    await page.goto('/');

    // Switch to Agents workspace mode
    await page.getByRole('tab', { name: 'Agents' }).click();

    // Open global provider picker and verify Subs, Local, API, and Add provider rows
    const trigger = page.locator('.provider-trigger');
    await trigger.click();
    const menu = page.getByRole('listbox', { name: 'AI providers' });
    await expect(menu).toBeVisible();
    await expect(menu.locator('.provider-option', { hasText: 'Claude Code' })).toContainText('Subs');
    await expect(menu.locator('.provider-option', { hasText: 'Ollama' })).toContainText('Local');
    await expect(menu.locator('.provider-option', { hasText: 'OpenRouter' })).toContainText('API');
    await expect(menu.locator('.provider-add-head')).toHaveText('Add provider');

    // Pick Ollama local provider
    await menu.locator('.provider-option', { hasText: 'Ollama' }).click();
    await expect(trigger).toContainText('Ollama');

    // Send a standard prompt and verify user message + mocked reply
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('summarize this repository');
    await page.getByRole('button', { name: '↑' }).click();

    await expect(page.locator('.user-bubble')).toContainText('summarize this repository');
    await expect(page.locator('.assistant-msg')).toContainText(
      'Mocked reply to: summarize this repository',
    );

    // Send a slow prompt and interrupt via Stop button
    await composer.fill('run slow analysis');
    await page.getByRole('button', { name: '↑' }).click();

    const stopBtn = page.getByRole('button', { name: 'Stop reply' });
    await expect(stopBtn).toBeVisible();
    await stopBtn.click();

    await expect(page.locator('.context-notice.stopped')).toContainText('Stopped by you');
    await expect(page.locator('.user-bubble')).toHaveCount(2);

    tracker.assertClean();
  });
});
