import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('native specifications (SC-04)', () => {
  test('creates a spec, edits it, sees a REQ parsed and archives it', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await page.getByRole('tab', { name: 'Agents' }).click();
    await expect(page.getByTestId('agents-tab-sessions')).toHaveAttribute('aria-selected', 'true');
    await page.getByTestId('agents-tab-specs').click();
    const view = page.getByTestId('specs-view');
    await expect(view).toContainText('No specifications found.');

    await view.getByTestId('spec-new').click();
    const form = view.getByTestId('spec-new-form');
    await form.getByLabel('Spec title').fill('Login rate limit');
    await expect(form).toContainText('SPEC-NNN-login-rate-limit');
    await form.getByTestId('spec-create').click();

    const detail = view.getByTestId('spec-detail');
    await expect(detail).toContainText('SPEC-001');
    await expect(detail.getByTestId('spec-detail-state')).toHaveText('Draft');
    // No approval control in this slice.
    await expect(detail.getByTestId('spec-transition-approved')).toHaveCount(0);

    await detail.getByTestId('spec-tab-spec').click();
    const area = detail.getByTestId('spec-textarea');
    const text = await area.inputValue();
    await area.fill(text.replace('- REQ-001: Describe the first requirement.', '- REQ-001: Describe the first requirement.\n- REQ-002: Users can log out.'));
    await detail.getByTestId('spec-save').click();
    await expect(detail).toContainText('Revision 2');

    await detail.getByTestId('spec-tab-requirements').click();
    await expect(detail.getByTestId('spec-requirements')).toContainText('REQ-002');
    await expect(detail.getByTestId('spec-requirements')).toContainText('Users can log out.');

    await detail.getByTestId('spec-tab-history').click();
    await expect(detail.getByTestId('spec-history')).toContainText('r2');

    await detail.getByTestId('spec-transition-awaiting_approval').click();
    await expect(detail.getByTestId('spec-detail-state')).toHaveText('Awaiting approval');
    await detail.getByTestId('spec-archive').click();
    await expect(detail.getByTestId('spec-detail-state')).toHaveText('Archived');

    await detail.getByRole('button', { name: 'All specs' }).click();
    await expect(view.getByTestId('spec-row')).toHaveCount(0);
    await view.getByLabel('State filter').selectOption('archived');
    await expect(view.getByTestId('spec-row')).toHaveCount(1);
    await expect(view.getByTestId('spec-row').getByTestId('spec-state')).toHaveText('Archived');

    tracker.assertClean();
  });
});
