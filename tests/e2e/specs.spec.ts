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

test.describe('Spec Kit import (SC-05)', () => {
  test('discovers, previews and imports a feature read-only', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByTestId('agents-tab-specs').click();
    const view = page.getByTestId('specs-view');
    await view.getByTestId('speckit-open').click();

    const dialog = view.getByTestId('speckit-dialog');
    await expect(dialog.getByTestId('speckit-verdict')).toHaveText('Supported');
    await expect(dialog.getByTestId('speckit-cli')).toContainText('not installed');
    await expect(dialog.getByTestId('speckit-active')).toContainText('specs/001-user-login');
    await expect(dialog.getByTestId('speckit-feature')).toHaveCount(2);
    await expect(dialog.getByLabel('Select specs/001-user-login')).toBeChecked();
    await expect(dialog.getByLabel('Select specs/002-plan-only')).toBeDisabled();

    await dialog.getByTestId('speckit-preview').click();
    const row = dialog.getByTestId('speckit-preview-row');
    await expect(row).toContainText('Feature Specification: User login');
    await expect(row).toContainText('FR- 1');
    await expect(row).toContainText('unverified convention; not stated in official docs');

    await dialog.getByTestId('speckit-import').click();
    await dialog.getByTestId('speckit-import-confirm').click();
    await expect(dialog.getByTestId('speckit-done')).toContainText('No files were written');
    await dialog.getByRole('button', { name: 'Close' }).click();

    const specRow = view.getByTestId('spec-row');
    await expect(specRow).toHaveCount(1);
    await expect(specRow.getByTestId('spec-source')).toHaveText('Spec Kit');
    await specRow.click();
    const detail = view.getByTestId('spec-detail');
    await expect(detail.getByTestId('spec-detail-source')).toHaveText('Spec Kit');
    await expect(detail.getByTestId('spec-speckit-note')).toBeVisible();
    await expect(detail.getByTestId('spec-open-editor')).toBeVisible();
    await expect(detail.getByTestId('spec-export')).toHaveCount(0);
    await detail.getByTestId('spec-tab-requirements').click();
    await expect(detail.getByTestId('spec-requirements')).toContainText('FR-001');
    await detail.getByTestId('spec-tab-spec').click();
    await expect(detail.getByTestId('spec-save')).toHaveCount(0);
    await expect(detail.getByTestId('spec-textarea')).toHaveAttribute('readonly', '');

    tracker.assertClean();
  });
});
