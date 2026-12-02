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

    // Settings opens as a dialog with a tab per category.
    await page.getByRole('button', { name: 'Settings' }).click();
    const settings = page.getByRole('dialog', { name: 'Settings' });
    await expect(settings).toBeVisible();
    await expect(settings.getByRole('tab', { name: 'General' })).toHaveAttribute('aria-selected', 'true');
    await expect(settings.getByText('Appearance')).toBeVisible();

    await settings.getByRole('tab', { name: 'AI' }).click();
    const aiWorkflow = settings.getByRole('region', { name: 'AI Workflow' });
    await expect(aiWorkflow).toBeVisible();
    await expect(aiWorkflow.locator('.badge')).toHaveText('Active');
    await aiWorkflow.getByLabel('Workflow preset').selectOption('economy');
    await expect(aiWorkflow.getByLabel('Max HTTP history messages')).toHaveValue('12');
    await expect(aiWorkflow.getByLabel('Suggest compact threshold percent')).toHaveValue('60');

    const aiProviders = settings.getByRole('region', { name: 'AI Providers' });
    await expect(aiProviders).toBeVisible();
    await expect(aiProviders).toContainText('Reachable · 1 model');
    await expect(aiProviders).toContainText('Opt-in metered API billing');
    await expect(aiProviders).toContainText('Keychain');

    // Arrow keys move between tabs.
    await settings.getByRole('tab', { name: 'AI' }).press('ArrowRight');
    await expect(settings.getByRole('tab', { name: 'Context' })).toBeFocused();
    await expect(settings.locator('.section-title', { hasText: 'Context index' })).toBeVisible();

    await settings.getByRole('tab', { name: 'System' }).click();
    await expect(settings.getByText('Runtime budget & language servers')).toBeVisible();
    await settings.getByRole('tab', { name: 'Extensions' }).click();
    await expect(settings.locator('.section-title', { hasText: 'Extensions' })).toBeVisible();

    await page.keyboard.press('Escape');
    await expect(settings).toBeHidden();

    tracker.assertClean();
  });
  test('diagnoses a failed CI job only after previewing the redacted log', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true, failedCiRun: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Ops' }).click();
    await page
      .locator('.ops-sidebar, aside[aria-label="Operations navigation"]')
      .getByRole('button', { name: /GitHub Actions/ })
      .click();

    await page.locator('.run-row', { hasText: 'broken build' }).click();
    await page.locator('.job-row', { hasText: 'frontend' }).click();
    await expect(page.locator('.logs-pre')).toContainText('exit code 1');

    await page.getByRole('button', { name: /Diagnose with agent/ }).click();
    const menu = page.getByRole('menu');
    if (await menu.isVisible()) await menu.getByRole('menuitem').first().click();

    const preview = page.getByTestId('diagnose-preview');
    await expect(preview).toBeVisible();
    const content = preview.getByTestId('diagnose-content');
    await expect(content).toContainText('NPM_TOKEN=[REDACTED]');
    await expect(content).not.toContainText('FakeE2eToken');
    await expect(preview.getByTestId('diagnose-redacted')).toContainText('1 value redacted');

    // Nothing leaves the app before consent.
    const sentBefore = await page.evaluate(
      () => (window as unknown as { __nostdSentPrompts?: unknown[] }).__nostdSentPrompts?.length ?? 0,
    );
    expect(sentBefore).toBe(0);

    await preview.locator('textarea').fill('Why does the tab count test fail?');
    await preview.getByTestId('diagnose-send').click();
    await expect(preview).toBeHidden();

    const sent = await page.evaluate(
      () => (window as unknown as { __nostdSentPrompts?: Array<{ prompt: string }> }).__nostdSentPrompts ?? [],
    );
    expect(sent).toHaveLength(1);
    expect(sent[0].prompt).toContain('Why does the tab count test fail?');
    expect(sent[0].prompt).toContain('NPM_TOKEN=[REDACTED]');
    expect(sent[0].prompt).not.toContain('FakeE2eToken');

    tracker.assertClean();
  });

  test('reviews a pull request against its base branch and shows advisory quality checks', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Ops' }).click();
    await page.locator('.ops-sidebar, aside[aria-label="Operations navigation"]').getByRole('button', { name: /Pull requests/ }).click();
    await page.getByRole('option', { name: /verify pull request inspector/ }).click();

    const inspector = page.getByRole('complementary', { name: 'Pull request details' });
    const checks = inspector.getByRole('group', { name: 'Quality checks' });
    await expect(checks).toContainText('Not reviewed yet');
    await expect(checks).toContainText('Advisory');

    await inspector.getByRole('button', { name: 'Review with AI agent' }).click();
    const menu = inspector.getByRole('menu');
    if (await menu.isVisible()) await menu.getByRole('menuitem').first().click();

    // Runs live in Agents → Review, on a PR-scoped request in the PR worktree.
    const panel = page.getByRole('region', { name: 'Code review' });
    await expect(panel).toContainText('Changes requested');
    await expect(panel).toContainText('advisory only');
    await expect(panel.getByRole('button', { name: 'Fix findings' })).toHaveCount(0);
    await expect(page.locator('.session-row').filter({ hasText: 'Review PR #42' })).toHaveCount(1);
    const req = await page.evaluate(() => (window as unknown as { __nostdReviewRequests: unknown[] }).__nostdReviewRequests.at(-1));
    expect(req).toMatchObject({ sourceSessionId: null, workdir: '/Users/e2e/demo-repo-worktrees/pr-42', input: { scope: 'branch', baseRef: 'main' } });

    await page.getByRole('tab', { name: 'Ops' }).click();
    await expect(checks).toContainText('Blocked');
    await expect(checks).toContainText('1 high · 1 low');
    await checks.getByRole('button', { name: 'Open review findings' }).click();
    await expect(page.getByRole('region', { name: 'Code review' })).toContainText('Unbounded agent event queue');

    tracker.assertClean();
  });

  test('narrow layout: a linked PR shows its task chip and records CI only on click (SC-16)', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await page.setViewportSize({ width: 900, height: 720 });
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Ops' }).click();
    await page.locator('.ops-sidebar, aside[aria-label="Operations navigation"]').getByRole('button', { name: /Pull requests/ }).click();
    const prRow = page.getByRole('option', { name: /verify pull request inspector/ });
    await expect(prRow.getByTestId('pr-task-chip')).toHaveText('Task TASK-0001 · SPEC-002');
    await prRow.click();
    const inspector = page.getByRole('complementary', { name: 'Pull request details' });
    await expect(inspector.getByRole('button', { name: 'Open task TASK-0001 in Agents' })).toBeVisible();
    const record = inspector.getByTestId('pr-record-ci');
    await record.focus();
    await expect(record).toBeFocused();
    await record.press('Enter');
    await expect(inspector).toContainText('CI passed (1 run); recorded as evidence.');
    tracker.assertClean();
  });
});
