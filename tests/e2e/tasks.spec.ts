import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('persistent tasks (SC-02)', () => {
  test('creates a task, lists it and moves it through legal states', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await page.getByRole('tab', { name: 'Agents' }).click();
    // Sessions stays the default sub-view.
    await expect(page.getByTestId('agents-tab-sessions')).toHaveAttribute('aria-selected', 'true');
    await expect(page.getByTestId('new-session-btn')).toBeVisible();

    await page.getByTestId('agents-tab-tasks').click();
    const view = page.getByTestId('tasks-view');
    await expect(view).toContainText('No tasks in this workspace yet.');

    await view.getByTestId('task-new').click();
    const form = view.getByTestId('task-new-form');
    // The focused repository is preselected.
    await expect(form.getByLabel('demo-repo')).toBeChecked();
    await form.getByLabel('Task title').fill('Add login rate limit');
    await form.getByLabel('Task description').fill('Limit to 5 attempts per minute.');
    await form.getByTestId('task-create').click();

    const row = view.getByTestId('task-row');
    await expect(row).toHaveCount(1);
    await expect(row).toContainText('TASK-0001');
    await expect(row).toContainText('Add login rate limit');
    await expect(row).toContainText('demo-repo');
    await expect(row.getByTestId('task-state')).toHaveText('Backlog');

    await row.click();
    const detail = view.getByTestId('task-detail');
    await expect(detail).toContainText('Limit to 5 attempts per minute.');
    await expect(detail.getByTestId('task-detail-state')).toHaveText('Backlog');
    // Only legal transitions are offered: backlog -> ready | canceled.
    await expect(detail.getByTestId('task-transition-running')).toHaveCount(0);
    await detail.getByTestId('task-transition-ready').click();
    await expect(detail.getByTestId('task-detail-state')).toHaveText('Ready');
    // Running is reached only by starting a run, never by a plain transition.
    await expect(detail.getByTestId('task-transition-running')).toHaveCount(0);
    await detail.getByTestId('task-start-run').click();
    await expect(detail.getByTestId('task-detail-state')).toHaveText('Running');
    await expect(detail.getByTestId('task-runs')).toContainText('demo-repo');
    // While the run is active only working states are offered.
    await expect(detail.getByTestId('task-transition-canceled')).toHaveCount(0);
    await detail.getByRole('button', { name: 'Done', exact: true }).click();
    await expect(detail.getByTestId('task-detail-state')).toHaveText('Needs approval');
    await detail.getByTestId('task-transition-completed').click();
    await expect(detail.getByTestId('task-detail-state')).toHaveText('Completed');

    await detail.getByRole('button', { name: 'All tasks' }).click();
    await expect(view.getByTestId('task-row').getByTestId('task-state')).toHaveText('Completed');

    // Back on Sessions, nothing changed.
    await page.getByTestId('agents-tab-sessions').click();
    await expect(page.getByTestId('new-session-btn')).toBeVisible();

    tracker.assertClean();
  });

  test('builds a stage context package from the task detail (SC-09)', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByTestId('agents-tab-tasks').click();
    const view = page.getByTestId('tasks-view');
    await view.getByTestId('task-new').click();
    await view.getByLabel('Task title').fill('Login page');
    await view.getByTestId('task-create').click();
    await view.getByTestId('task-row').click();

    const ctx = view.getByTestId('task-context');
    await expect(ctx).toContainText('Link a spec to choose the requirements');
    await ctx.getByTestId('task-context-stage').selectOption('review');
    await ctx.getByTestId('task-context-build').click();
    await expect(ctx.getByTestId('context-package-task')).toContainText('Review');
    await expect(ctx.getByTestId('context-package-evidence')).toContainText('mandatory');
    await expect(ctx.getByTestId('context-package-evidence')).toContainText('acceptance');
    await expect(ctx.getByTestId('context-package-count')).toHaveText('3');
    // No run with a live session: nothing can be attached or sent.
    await expect(ctx.getByTestId('task-context-attach')).toBeDisabled();
    await expect(ctx.getByTestId('task-context-no-session')).toBeVisible();
    tracker.assertClean();
  });
});
