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
    // SC-13: CLI actions are disabled with a clear reason when not installed.
    const actions = dialog.getByTestId('speckit-actions');
    await expect(actions.getByTestId('speckit-actions-missing')).toContainText('uv tool install specify-cli');
    await expect(actions.getByTestId('speckit-action-preview')).toBeDisabled();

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
    // SC-13: agent commands are inserted into a composer, never run; no session here.
    await detail.getByTestId('speckit-agent-open').click();
    const cmd = detail.getByTestId('speckit-agent-cmd');
    await expect(cmd.getByTestId('speckit-agent-no-session')).toBeVisible();
    await expect(cmd.getByTestId('speckit-agent-insert')).toBeDisabled();

    tracker.assertClean();
  });
});

test.describe('plans, approvals and workflow gates (SC-06)', () => {
  test('approve spec and plan, gate a spec-driven run, then refuse it after an edit', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    // Two tasks; the first one stays Direct.
    await page.getByTestId('agents-tab-tasks').click();
    const tasks = page.getByTestId('tasks-view');
    for (const t of ['Gated work', 'Gated later']) {
      await tasks.getByTestId('task-new').click();
      await tasks.getByTestId('task-new-form').getByLabel('Task title').fill(t);
      await tasks.getByTestId('task-create').click();
    }

    // Draft -> awaiting approval -> approved.
    await page.getByTestId('agents-tab-specs').click();
    const view = page.getByTestId('specs-view');
    await view.getByTestId('spec-new').click();
    await view.getByTestId('spec-new-form').getByLabel('Spec title').fill('Login gates');
    await view.getByTestId('spec-create').click();
    const detail = view.getByTestId('spec-detail');
    await expect(detail.getByTestId('spec-approve')).toHaveCount(0);
    await detail.getByTestId('spec-transition-awaiting_approval').click();
    await detail.getByTestId('spec-approve').click();
    await expect(detail.getByTestId('spec-detail-state')).toHaveText('Approved');

    // Create plan from the template, then approve it.
    await expect(detail.getByTestId('spec-tab-plan')).toHaveCount(0);
    await detail.getByTestId('plan-create').click();
    await expect(detail.getByTestId('spec-tab-plan')).toBeVisible();
    await detail.getByTestId('spec-tab-plan').click();
    await expect(detail.getByTestId('plan-textarea')).toHaveValue(/## Validation matrix/);
    await expect(detail.getByTestId('plan-state')).toContainText('Draft');
    await detail.getByTestId('plan-approve').click();
    await expect(detail.getByTestId('plan-state')).toContainText('Approved');
    await detail.getByTestId('spec-tab-history').click();
    await expect(detail.getByTestId('spec-approvals')).toContainText('Spec approved');
    await expect(detail.getByTestId('spec-approvals')).toContainText('Plan approved');

    // Link both tasks to the spec in spec-driven (lean) mode.
    await page.getByTestId('agents-tab-tasks').click();
    for (const t of ['Gated work', 'Gated later']) {
      await tasks.getByTestId('task-row').filter({ hasText: t }).click();
      const td = tasks.getByTestId('task-detail');
      await td.getByTestId('task-spec-picker').selectOption({ label: 'SPEC-001 Login gates' });
      await td.getByTestId('task-spec-save').click();
      await td.getByTestId('task-mode-picker').selectOption({ label: 'Spec-driven (lean)' });
      await td.getByTestId('task-mode-save').click();
      await expect(td.getByTestId('task-gates-summary')).toHaveText('All gates met.');
      await expect(td.getByTestId('task-gates')).toContainText('Met');
      await td.getByTestId('task-transition-ready').click();
      await expect(td.getByTestId('task-detail-state')).toHaveText('Ready');
      await td.getByRole('button', { name: 'All tasks' }).click();
    }
    await tasks.getByTestId('task-row').filter({ hasText: 'Gated work' }).click();
    let td = tasks.getByTestId('task-detail');
    await td.getByTestId('task-start-run').click();
    await expect(td.getByTestId('task-detail-state')).toHaveText('Running');
    await expect(td.getByTestId('task-stages')).toContainText('Implement');
    await td.getByRole('button', { name: 'All tasks' }).click();

    // Edit the approved spec: approval superseded, plan stale.
    await page.getByTestId('agents-tab-specs').click();
    // The spec detail is still open.
    await detail.getByTestId('spec-tab-spec').click();
    const area = detail.getByTestId('spec-textarea');
    await area.fill((await area.inputValue()) + '\n- REQ-002: Changed after approval.\n');
    await detail.getByTestId('spec-save').click();
    await expect(detail.getByTestId('spec-detail-state')).toHaveText('Clarifying');
    await expect(detail.getByTestId('spec-stale')).toContainText('spec.md changed after approval');
    await expect(detail.getByTestId('plan-stale')).toBeVisible();

    // The second task's run is refused with the unmet gates as text.
    await page.getByTestId('agents-tab-tasks').click();
    await tasks.getByTestId('task-row').filter({ hasText: 'Gated later' }).click();
    td = tasks.getByTestId('task-detail');
    await td.getByTestId('task-start-run').click();
    await expect(tasks.getByRole('alert')).toContainText('The task run cannot be started yet');
    await expect(tasks.getByRole('alert')).toContainText('Spec approved for the current files');
    await expect(td.getByTestId('task-detail-state')).toHaveText('Ready');
    await expect(td.getByTestId('task-gates')).toContainText('Not met');

    tracker.assertClean();
  });
});

test.describe('evidence and coverage (SC-10)', () => {
  test('runs a declared command only on click, links ACs, records manual evidence and a waiver', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.addInitScript(() => {
      (window as unknown as { __mockValidation?: boolean }).__mockValidation = true;
    });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByTestId('agents-tab-specs').click();
    const view = page.getByTestId('specs-view');
    await view.getByTestId('spec-new').click();
    await view.getByTestId('spec-new-form').getByLabel('Spec title').fill('Login');
    await view.getByTestId('spec-new-form').getByTestId('spec-create').click();
    const detail = view.getByTestId('spec-detail');

    await detail.getByTestId('spec-tab-spec').click();
    const area = detail.getByTestId('spec-textarea');
    await area.fill(
      '# Login\n\n## Functional requirements\n\n- REQ-001: Users can log in.\n- REQ-002: Users can log out.\n\n## Acceptance criteria\n\n- AC-001 (REQ-001): Login works.\n- AC-002 (REQ-002): Logout works.\n',
    );
    await detail.getByTestId('spec-save').click();
    await expect(detail).toContainText('Revision 2');

    await detail.getByTestId('spec-tab-overview').click();
    await expect(detail.getByTestId('spec-coverage-summary')).toHaveText('0 of 2 requirements verified');

    await detail.getByTestId('spec-tab-evidence').click();
    const ev = detail.getByTestId('spec-evidence');
    await expect(ev.getByTestId('evidence-summary')).toHaveText('0 of 2 requirements verified');
    await expect(ev.getByTestId('evidence-req')).toHaveCount(2);
    await expect(ev.getByTestId('evidence-req-state').first()).toContainText('Unverified');

    // The exact argv is shown before anything runs.
    await ev.getByTestId('evidence-run-open').click();
    await expect(ev.getByTestId('evidence-run-warning')).toContainText('No sandbox; network and your home directory are');
    await expect(ev.getByTestId('evidence-argv')).toHaveText('pnpm test -- --grep "login page"');
    await expect(ev.getByTestId('evidence-run-result')).toHaveCount(0);
    await ev.getByTestId('evidence-run-unit').click();
    await expect(ev.getByTestId('evidence-run-result')).toContainText('Pass');
    // A generic pass verifies nothing until linked.
    await expect(ev.getByTestId('evidence-summary')).toHaveText('0 of 2 requirements verified');
    await ev.getByTestId('evidence-run-result').getByLabel(/AC-001/).check();
    await ev.getByTestId('evidence-link').click();
    await expect(ev.getByTestId('evidence-summary')).toHaveText('1 of 2 requirements verified');
    await expect(ev.getByTestId('evidence-row').first()).toContainText('Command unit');

    // Manual evidence needs a note.
    await ev.getByTestId('evidence-manual-open').click();
    const manual = ev.getByTestId('evidence-manual-panel');
    await manual.getByLabel(/AC-002/).check();
    await expect(manual.getByTestId('evidence-manual-save')).toBeDisabled();
    await manual.getByLabel('What was checked (required)').fill('Logged out by hand');
    await manual.getByTestId('evidence-manual-save').click();
    await expect(ev.getByTestId('evidence-summary')).toHaveText('2 of 2 requirements verified');
    await expect(ev).toContainText('Manual');

    // A waiver is shown separately and is not a pass.
    await ev.getByTestId('evidence-waive-open').click();
    const waive = ev.getByTestId('evidence-waive-panel');
    await waive.getByLabel('Waive target').selectOption('REQ-002');
    await expect(waive.getByTestId('evidence-waive-save')).toBeDisabled();
    await waive.getByLabel('Reason (required)').fill('Covered by QA sign-off');
    await waive.getByTestId('evidence-waive-save').click();
    await expect(ev.getByTestId('evidence-summary')).toHaveText('1 of 2 requirements verified · 1 waived');
    await expect(ev.getByTestId('evidence-waivers')).toContainText('Covered by QA sign-off');
    tracker.assertClean();
  });
});
