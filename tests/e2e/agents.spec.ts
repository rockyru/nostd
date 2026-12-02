import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('agents workspace and provider picker', () => {
  test('shows Subs/Local/API provider badges, strategy picker, orchestration view, sends prompt, and stops slow reply in place', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });

    await page.goto('/');

    // Switch to Agents mode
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

    // Execution settings open from the composer and apply only on "Apply settings"
    const strategyTrigger = page.getByTestId('composer-execution-settings');
    await expect(strategyTrigger).toContainText('Balanced');
    await strategyTrigger.click();
    const strategyDialog = page.getByRole('dialog', { name: 'Execution settings' });
    await expect(strategyDialog).toBeVisible();
    await expect(strategyDialog).toContainText('Performance');
    await expect(strategyDialog).toContainText('Precision');
    await expect(strategyDialog).toContainText('Manual');
    // Ollama has no subscription account or reasoning effort to configure.
    await expect(strategyDialog.getByTestId('execution-account')).toHaveCount(0);
    await expect(strategyDialog.getByTestId('execution-effort')).toHaveCount(0);
    const apply = strategyDialog.getByTestId('execution-apply');
    await expect(apply).toBeDisabled();
    await strategyDialog.getByRole('radio', { name: /Economy/ }).click();
    await expect(strategyTrigger).toContainText('Balanced');
    await apply.click();
    await expect(strategyDialog).toBeHidden();
    await expect(strategyTrigger).toContainText('Economy');
    // Cancel discards a change.
    await strategyTrigger.click();
    await strategyDialog.getByRole('radio', { name: /Precision/ }).click();
    await strategyDialog.getByRole('button', { name: 'Cancel' }).click();
    await expect(strategyTrigger).toContainText('Economy');

    // Open Orchestration inspector tab
    await page.getByRole('tab', { name: 'Orchestration' }).click();
    const orchView = page.getByRole('region', { name: 'Agent orchestration workflow' });
    await expect(orchView).toBeVisible();
    await expect(orchView).toContainText('Research');
    await expect(orchView).toContainText('Implementation');
    await expect(orchView).toContainText('Validation');
    // Inferred stages are labelled as such, separately from real delegations.
    await expect(orchView).toContainText('inferred from observed tool activity');
    await expect(orchView.getByRole('list', { name: 'Workflow stages' }).locator('li')).toHaveCount(4);
    await expect(orchView).toContainText('Independent review');

    // Delegated subagents are collapsible and only list provider-reported delegations
    await orchView.getByText('Delegated subagents').click();
    await expect(orchView).toContainText('No subagents reported this turn');
    await orchView.getByText('Delegated subagents').click();

    // Full-screen canvas opens and closes with Escape
    await orchView.getByRole('button', { name: 'Open orchestration canvas' }).first().click();
    const canvas = page.getByRole('dialog', { name: 'Orchestration canvas' });
    await expect(canvas).toBeVisible();
    await expect(canvas).toContainText('Validation');
    await page.keyboard.press('Escape');
    await expect(canvas).toBeHidden();
    await page.getByRole('tab', { name: 'Context' }).click();

    // Send a standard prompt and verify user message + mocked reply
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('summarize this repository');
    await page.getByRole('button', { name: 'Send', exact: true }).click();

    await expect(page.locator('.user-bubble')).toContainText('summarize this repository');
    await expect(page.locator('.assistant-msg')).toContainText(
      'Mocked reply to: summarize this repository',
    );
    await expect(page.locator('.session-env')).toContainText('Session edits');
    await expect(page.locator('.session-env')).toContainText('0 files');
    await expect(page.locator('.session-env')).toContainText('2 uncommitted in repo');

    // Send a slow prompt and interrupt via Stop button
    await composer.fill('run slow analysis');
    await page.getByRole('button', { name: 'Send', exact: true }).click();

    const stopBtn = page.getByRole('button', { name: 'Stop reply' });
    await expect(stopBtn).toBeVisible();
    await stopBtn.click();

    await expect(page.locator('.context-notice.stopped')).toContainText('Stopped by you');
    await expect(page.locator('.user-bubble')).toHaveCount(2);

    tracker.assertClean();
  });

  test('runs a user-triggered read-only code review and sends fixes on request', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('add a bounded queue');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: add a bounded queue');

    await page.getByRole('tab', { name: 'Review' }).click();
    const panel = page.getByRole('region', { name: 'Code review' });
    await expect(panel).toContainText('Independent code review');
    await expect(panel.getByLabel('Review depth')).toHaveValue('standard');
    // Subscription provider: no automatic loop offered.
    await expect(panel).toContainText('available only for metered API');
    await expect(panel.getByLabel('Auto-fix and re-review')).toHaveCount(0);
    await panel.getByRole('button', { name: 'Run review' }).click();

    // Reviewer runs in its own session; its report is collected when the turn ends.
    await expect(panel).toContainText('Changes requested');
    await expect(panel).toContainText('Unbounded agent event queue');
    await expect(panel).toContainText('Changes requested');
    await expect(page.getByRole('tab', { name: /Review/ })).toContainText('2');

    await panel.getByRole('button', { name: /Unused configuration constant/ }).click();
    await panel.getByRole('button', { name: 'Dismiss', exact: true }).click();
    await panel.getByRole('group', { name: 'Dismiss reason' }).getByRole('button', { name: 'False positive' }).click();
    // Dismissed findings are listed separately, with the reason.
    await expect(panel.getByTestId('review-dismissed')).toContainText('1');
    await panel.getByTestId('review-dismissed').locator('summary').click();
    await expect(panel.getByTestId('review-dismissed')).toContainText('False positive');
    await expect(panel.getByRole('region', { name: 'Findings' }).locator('.rv-findings')).not.toContainText(
      'Unused configuration constant',
    );

    // Opening a finding shows it in the Editor margin, with a findings bar.
    await panel.getByRole('button', { name: /Unbounded agent event queue/ }).click();
    await panel.getByRole('button', { name: 'src/App.vue:3' }).click();
    await expect(page.locator('.review-findings-bar')).toContainText('1 high in this file');
    await expect(page.locator('.monaco-host .nostd-review-high')).toHaveCount(1);
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByRole('tab', { name: /Review/ }).click();

    // Fixes go back to the implementation session only on click.
    await panel.getByRole('button', { name: 'Fix findings' }).click();
    await expect(page.locator('.user-bubble').last()).toContainText('Unbounded agent event queue');
    await expect(page.locator('.user-bubble').last()).not.toContainText('Unused configuration constant');
    await expect(page.locator('.review-banner')).toContainText('1 high');

    tracker.assertClean();
  });

  test('runs the bounded auto-fix loop only for a metered API provider', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    await page.locator('.provider-trigger').click();
    await page
      .getByRole('listbox', { name: 'AI providers' })
      .locator('.provider-option', { hasText: 'OpenRouter' })
      .click();
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('add a bounded queue');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: add a bounded queue');

    await page.getByRole('tab', { name: 'Review' }).click();
    const panel = page.getByRole('region', { name: 'Code review' });
    await panel.getByLabel('Auto-fix and re-review').check();
    await panel.getByLabel('Maximum fix rounds').selectOption('1');
    await panel.getByRole('button', { name: 'Run review' }).click();

    // Review 1 → automatic fix → review 2 → cap reached (mock always finds issues).
    await expect(panel).toContainText('review 2 of 2', { timeout: 10_000 });
    await expect(panel).toContainText('Stopped after 1 fix round', { timeout: 10_000 });
    await expect(page.locator('.session-row').filter({ hasText: 'Review 2:' })).toHaveCount(1);

    tracker.assertClean();
  });
  test('shows a review as outdated once the files change, and asks for another review', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByPlaceholder('Ask anything about this project...').fill('add a bounded queue');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: add a bounded queue');

    await page.getByRole('tab', { name: 'Review' }).click();
    const panel = page.getByRole('region', { name: 'Code review' });
    await expect(panel).toContainText('Not reviewed');
    await panel.getByRole('button', { name: 'Run review' }).click();
    await expect(panel).toContainText('Changes requested');
    await expect(panel.getByRole('button', { name: 'Fix findings' })).toBeVisible();
    await panel.getByRole('button', { name: 'Dismiss all' }).click();
    await panel.getByRole('button', { name: 'Open source session' }).click();
    await expect(panel).toContainText('Ready for approval');
    // No unresolved findings: no Fix findings button.
    await expect(panel.getByRole('button', { name: 'Fix findings' })).toHaveCount(0);

    // The agent edits a file: the change-set fingerprint no longer matches.
    await page.evaluate(() => {
      (window as unknown as { __nostdTreeId: string }).__nostdTreeId = 'b'.repeat(40);
    });
    await page.getByRole('tab', { name: 'Orchestration' }).click();
    const orch = page.getByRole('region', { name: 'Agent orchestration workflow' });
    await expect(orch).toContainText('Review outdated');
    await page.getByRole('tab', { name: 'Review' }).click();
    await expect(panel).toContainText('Review outdated');
    await expect(panel.getByRole('button', { name: 'Run another review' })).toBeVisible();
    await expect(panel.getByRole('button', { name: 'Approve & commit' })).toHaveCount(0);
    tracker.assertClean();
  });

  test('commits only after a clean review and an explicit human approval', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('add a bounded queue');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: add a bounded queue');

    await page.getByRole('tab', { name: 'Review' }).click();
    const panel = page.getByRole('region', { name: 'Code review' });
    await panel.getByRole('button', { name: 'Run review' }).click();
    await expect(panel).toContainText('Changes requested');
    // Open findings: no approval step yet.
    await expect(panel.getByRole('button', { name: 'Approve & commit' })).toHaveCount(0);

    await panel.getByRole('button', { name: 'Dismiss all' }).click();
    // The reviewer's chat can't commit: the primary action sends you to the
    // session that owns the changes, where approval happens.
    await expect(panel).toContainText('Source session required');
    await panel.getByRole('button', { name: 'Open source session' }).click();
    await expect(panel).toContainText('Ready for approval');
    const message = panel.getByLabel('Commit message');
    await expect(message).toHaveValue(/Findings dismissed by the approver: 2\./);
    await message.fill('Bound the agent event queue');
    await panel.getByRole('button', { name: 'Approve & commit' }).click();

    await expect(panel.getByTestId('review-approved')).toContainText('c0ffee00');
    await expect(panel.getByTestId('review-approved')).toContainText('feat/e2e-demo');

    // Push & open PR is a second, separate click with editable fields.
    const publish = panel.getByRole('group', { name: 'Open pull request' });
    await expect(publish.getByLabel('Pull request title')).toHaveValue('Bound the agent event queue');
    await expect(publish.getByLabel('Pull request description')).toHaveValue(/Dismissed by the approver/);
    await publish.getByLabel('Base branch').fill('develop');
    await publish.getByLabel('Open as draft').check();
    await publish.getByRole('button', { name: 'Push & open PR' }).click();
    await expect(panel).toContainText('Pull request opened: https://github.com/rockyru/nostd/pull/99');
    const published = await page.evaluate(() => (window as unknown as { __nostdPublished: Record<string, unknown>[] }).__nostdPublished);
    expect(published).toHaveLength(1);
    expect(published[0]).toMatchObject({ base: 'develop', draft: true, title: 'Bound the agent event queue', approvedSha: 'c0ffee'.padEnd(40, '0') });

    // The approval was recorded, consumed by the commit, and survives a
    // reload (stored through review_run_save, not localStorage).
    await page.reload();
    await page.getByRole('tab', { name: 'Agents' }).click();
    const db = await page.evaluate(
      () => (window as unknown as { __nostdReviewDb: { runs: Array<{ approval: { message: string } | null }>; approvals: Array<{ consumedMs: number | null }> } }).__nostdReviewDb,
    );
    expect(db.runs.at(-1)?.approval?.message).toBe('Bound the agent event queue');
    expect(db.approvals).toHaveLength(1);
    expect(db.approvals[0].consumedMs).not.toBeNull();
    expect(await page.evaluate(() => localStorage.getItem('nostd.review.runs'))).toBeNull();

    tracker.assertClean();
  });
  test('uses the reviewer picked for the strategy and keeps the loop off for a subscription reviewer', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    await page.locator('.provider-trigger').click();
    await page
      .getByRole('listbox', { name: 'AI providers' })
      .locator('.provider-option', { hasText: 'OpenRouter' })
      .click();
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('add a bounded queue');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: add a bounded queue');

    await page.getByRole('tab', { name: 'Review' }).click();
    const panel = page.getByRole('region', { name: 'Code review' });
    await expect(panel.getByLabel('Auto-fix and re-review')).toHaveCount(1);
    // A subscription reviewer would run unattended in the loop: not offered.
    await panel.getByLabel('Reviewer provider').selectOption('claude-terminal');
    await panel.getByLabel('Reviewer model').fill('opus');
    await panel.getByLabel('Reviewer model').blur();
    await expect(panel.getByLabel('Auto-fix and re-review')).toHaveCount(0);
    await expect(panel).toContainText("The reviewer uses your plan's quota");
    await panel.getByRole('button', { name: 'Run review' }).click();
    await expect(panel).toContainText('Changes requested');

    const sent = await page.evaluate(
      () => (window as unknown as { __nostdSentPrompts: { provider: string; model: string | null; prompt: string }[] }).__nostdSentPrompts,
    );
    const reviewPrompt = sent.find((p) => p.prompt.includes('READ-ONLY REVIEW'));
    expect(reviewPrompt).toMatchObject({ provider: 'claude-terminal', model: 'opus' });
    const saved = await page.evaluate(() => JSON.parse(localStorage.getItem('nostd.review.reviewers') ?? '{}'));
    expect(Object.values(saved)).toEqual([{ provider: 'claude-terminal', model: 'opus' }]);

    tracker.assertClean();
  });
  test('continues an open Claude chat on another account', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByTestId('new-session-btn').click();
    await page.getByPlaceholder('Ask anything about this project...').fill('hello');
    await page.getByRole('button', { name: 'Send', exact: true }).click();

    const settings = page.getByTestId('composer-execution-settings');
    await expect(settings).toHaveAttribute('title', /account Default/);
    await settings.click();
    const dialog = page.getByRole('dialog', { name: 'Execution settings' });
    const account = dialog.getByTestId('execution-account');
    await expect(account).toContainText('Default');
    await expect(dialog.getByTestId('execution-account-hint')).toContainText('continues this chat');
    await account.click();
    await dialog.locator('.xs-account', { hasText: 'Work' }).click();
    await expect(account).toContainText('Work');
    await dialog.getByTestId('execution-apply').click();
    await expect(dialog).toBeHidden();

    await expect(settings).toHaveAttribute('title', /account Work/);
    await expect(page.locator('.new-session-git-note')).toContainText('This chat now continues on Work');
    const moveArgs = await page.evaluate(() => {
      const calls = (
        window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string; args: Record<string, unknown> }> } }
      ).__NOSTD_E2E__.invokedCommands.filter((c) => c.cmd === 'agent_continue_on_profile');
      return calls[calls.length - 1]?.args;
    });
    expect(moveArgs).toMatchObject({ fromProfileId: null, toProfileId: 'work-1' });
    // The session stays open (not ended).
    await expect(page.locator('.session-row')).toHaveCount(1);
    expect(tracker.errors).toEqual([]);
  });
});

test.describe('nostd context package (SC-08)', () => {
  test('builds a package in the Context tab and attaches it to the composer without sending', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('summarize this repository');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: summarize this repository');

    await page.getByRole('tab', { name: 'Context' }).click();
    // Existing sections stay; the package section comes below them.
    await expect(page.getByText('CONTEXT WINDOW')).toBeVisible();
    const section = page.getByTestId('context-package');
    await expect(section).toBeVisible();
    await expect(section.getByTestId('context-package-index')).toHaveText(
      'Not indexed; enable in Settings → Context index',
    );
    await expect(section.getByTestId('context-package-strategy')).toHaveText('Balanced');
    await expect(section.getByLabel('Query')).toHaveValue('summarize this repository');

    await section.getByTestId('context-package-build').click();
    await expect(section.getByTestId('context-package-tokens')).toHaveText('~1.4k / 12k est. tokens');
    await expect(section).toContainText('provider may still read');
    await expect(section).toContainText('Warning: 1 candidate(s) changed on disk');
    await expect(section.getByTestId('context-package-excluded')).toContainText('2 possible secrets');
    const evidence = section.getByTestId('context-package-evidence');
    await expect(evidence.locator('li')).toHaveCount(3);
    await expect(evidence).toContainText('src/main.ts:1-24');
    await expect(evidence).toContainText('lexical');
    await expect(evidence).toContainText('instructions');

    await section.getByTestId('context-package-attach').click();
    await expect(section).toContainText('Nothing is sent until you press Send');
    await expect(page.locator('.cmp-file-chip', { hasText: 'nostd-context-0f3c2a1b.md' })).toBeVisible();
    // Attaching does not send anything.
    await expect(page.locator('.user-bubble')).toHaveCount(1);

    tracker.assertClean();
  });
});

test.describe('engineering memory and Spec Kit agent commands (SC-13, SC-14)', () => {
  test('adds approved memory in the Context tab and approves a task proposal', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();

    // A proposal from a task stays pending.
    await page.getByTestId('agents-tab-tasks').click();
    const view = page.getByTestId('tasks-view');
    await view.getByTestId('task-new').click();
    await view.getByLabel('Task title').fill('Memory task');
    await view.getByTestId('task-create').click();
    await view.getByTestId('task-row').click();
    const tm = view.getByTestId('task-memory');
    await tm.getByRole('button', { name: 'Propose memory…' }).click();
    await tm.getByLabel('Proposed memory text').fill('Use typed IPC only');
    await tm.getByRole('button', { name: 'Propose', exact: true }).click();
    await expect(tm).toContainText('Proposed.');

    await page.getByTestId('agents-tab-sessions').click();
    await page.getByRole('tab', { name: 'Context' }).click();
    const mem = page.getByTestId('memory-section');
    await expect(mem.getByTestId('memory-pending')).toHaveCount(1);
    await expect(mem.getByTestId('memory-approved')).toHaveCount(0);
    await mem.getByTestId('memory-approve').click();
    await expect(mem.getByTestId('memory-approved')).toHaveCount(1);
    await expect(mem.getByTestId('memory-pending')).toHaveCount(0);

    await mem.getByTestId('memory-add-open').click();
    await mem.getByLabel('Memory text').fill('Errors use AppError');
    await mem.getByTestId('memory-add-save').click();
    await expect(mem.getByTestId('memory-approved')).toHaveCount(2);
    await expect(mem).toContainText('Errors use AppError');

    tracker.assertClean();
  });

  test('inserts a Spec Kit command into the session composer without sending', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    await page.getByRole('tab', { name: 'Agents' }).click();
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('hello');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: hello');

    await page.getByTestId('agents-tab-specs').click();
    const specs = page.getByTestId('specs-view');
    await specs.getByTestId('speckit-open').click();
    const dialog = specs.getByTestId('speckit-dialog');
    await dialog.getByTestId('speckit-preview').click();
    await dialog.getByTestId('speckit-import').click();
    await dialog.getByTestId('speckit-import-confirm').click();
    await dialog.getByRole('button', { name: 'Close' }).click();

    await specs.getByTestId('speckit-agent-open-list').click();
    const cmd = specs.getByTestId('speckit-agent-cmd');
    await cmd.getByTestId('speckit-agent-command').selectOption('plan');
    await cmd.getByTestId('speckit-agent-args').fill('use the existing auth module');
    await expect(cmd.getByTestId('speckit-agent-preview')).toHaveText('/speckit.plan use the existing auth module');
    await cmd.getByLabel('/speckit-plan').check();
    await expect(cmd.getByTestId('speckit-agent-preview')).toHaveText('/speckit-plan use the existing auth module');
    await cmd.getByTestId('speckit-agent-insert').click();

    await expect(composer).toHaveValue('/speckit-plan use the existing auth module');
    // Inserted, not sent.
    await expect(page.locator('.user-bubble')).toHaveCount(1);

    tracker.assertClean();
  });
});

test.describe('file panel beside the agent chat', () => {
  test('shows open files with close buttons and can be closed', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await page.locator('.tree-row', { hasText: 'README.md' }).click();
    await expect(page.locator('.tabstrip .tab.active .tab-name')).toHaveText('README.md');

    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByRole('button', { name: 'Split Editor' }).click();

    const strip = page.getByTestId('split-agent-tabstrip');
    await expect(strip).toBeVisible();
    await expect(strip.locator('.tab.active .tab-name')).toHaveText('README.md');

    // The close button hides the panel but keeps the file open.
    await page.getByTestId('split-agent-close').click();
    await expect(strip).toBeHidden();
    await expect(page.locator('.editor-column')).toHaveCount(0);

    // Closing the last file also closes the panel.
    await page.getByRole('button', { name: 'Split Editor' }).click();
    await expect(strip).toBeVisible();
    await strip.getByRole('button', { name: 'Close README.md' }).click();
    await expect(strip).toBeHidden();
    await expect(page.locator('.editor-column')).toHaveCount(0);

    tracker.assertClean();
  });
});

test.describe('session-aware terminal and changes', () => {
  test('terminal, changes list and diffs follow the selected chat folder', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    const calls = (cmd: string) =>
      page.evaluate(
        (name) =>
          (
            window as unknown as {
              __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string; args: Record<string, unknown> }> };
            }
          ).__NOSTD_E2E__.invokedCommands
            .filter((c) => c.cmd === name)
            .map((c) => c.args),
        cmd,
      );
    const worktree = '/Users/e2e/demo-repo-worktrees/sess-e2e-1';

    // Start a chat in its own worktree.
    await page.getByRole('tab', { name: 'Agents' }).click();
    await page.getByLabel('Start new session in an isolated Git worktree').check();
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('hello');
    await page.getByRole('button', { name: 'Send', exact: true }).click();
    await expect(page.locator('.assistant-msg')).toContainText('Mocked reply to: hello');

    // The terminal opens in the chat's worktree.
    await page.getByRole('button', { name: 'Toggle Terminal' }).click();
    const drawer = page.locator('.terminal-panel:not(.embedded)');
    const folder = drawer.getByTestId('terminal-folder');
    await expect(folder).toHaveText('sess-e2e-1');
    await expect.poll(async () => (await calls('pty_spawn')).map((a) => a.workdir)).toEqual([worktree]);

    // A new chat (no session yet) uses the workspace root, in its own shell.
    await page.getByRole('button', { name: 'New agent session' }).first().click();
    await expect(folder).toBeHidden();
    await expect.poll(async () => (await calls('pty_spawn')).map((a) => a.workdir)).toEqual([worktree, null]);

    // Picking the chat again brings back its shell instead of starting another.
    await page.locator('.session-row').first().click();
    await expect(folder).toHaveText('sess-e2e-1');
    await expect(drawer.locator('.term-tab')).toHaveCount(1);
    expect(await calls('pty_spawn')).toHaveLength(2);

    // The inspector lists the worktree's changes, not the workspace root's.
    const changes = page.locator('.insp-working-tree');
    await changes.locator('summary').click();
    await expect(changes).toContainText('Worktree changes');
    await expect(changes).toContainText('src/worktree-only.ts');
    await expect(changes).not.toContainText('README.md');

    // Its diff is read from the worktree.
    await changes.getByRole('button', { name: /worktree-only\.ts/ }).click();
    await expect.poll(async () => (await calls('agent_git_file_diff')).map((a) => a.workdir)).toEqual([worktree]);
    await expect(page.getByTestId('split-agent-tabstrip')).toContainText('worktree-only.ts · sess-e2e-1');

    // Ending the chat closes the shell opened for its worktree; the root shell stays.
    const row = page.locator('.session-row').first();
    await row.hover();
    await row.getByRole('button', { name: 'End session' }).click();
    await expect(folder).toBeHidden();
    await expect.poll(async () => (await calls('pty_close')).map((a) => a.sessionId)).toEqual(['pty-e2e-1']);
    await expect(drawer.locator('.term-tab')).toHaveCount(1);

    tracker.assertClean();
  });
});
