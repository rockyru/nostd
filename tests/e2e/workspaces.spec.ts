import { expect, test } from '@playwright/test';
import { installTauriMock, trackPageErrors } from './helpers/tauriMock';

test.describe('multi-repository workspaces', () => {
  test('labels the top switcher Mode and groups repositories under a named workspace', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    await expect(page.locator('.mode-label')).toHaveText('Mode');

    // The last opened folder is wrapped in a workspace of its own on first launch.
    const trigger = page.getByTestId('workspace-switcher');
    await expect(trigger).toContainText('demo-repo');
    await trigger.click();
    const panel = page.getByTestId('workspace-panel');
    await expect(panel.getByTestId('workspace-row')).toHaveCount(1);
    await expect(panel.getByTestId('workspace-row')).toContainText('1 repository');
    await expect(panel.getByTestId('repository-row')).toContainText('demo-repo');

    // Create a second workspace; its first repository is picked right away.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    await panel.getByTestId('create-workspace').click();
    await panel.getByTestId('new-workspace-name').fill('PULSE Engineering');
    await panel.getByRole('button', { name: 'Create' }).click();
    await expect(trigger).toContainText('PULSE Engineering');

    // Add a second repository to it.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-web';
    });
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await trigger.click();
    await expect(panel.getByTestId('repository-row')).toHaveText([/pulse-api/, /pulse-web/]);
    await expect(
      panel.getByTestId('workspace-row').filter({ hasText: 'PULSE Engineering' }),
    ).toContainText('2 repositories');

    // Switch back to the first workspace: its repository is reopened.
    await panel.getByTestId('workspace-row').filter({ hasText: 'demo-repo' }).getByRole('menuitem').click();
    await expect(trigger).toContainText('demo-repo');

    expect(tracker.errors).toEqual([]);
  });

  test('declares repository dependencies and shows the resulting order', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    for (const folder of ['/tmp/pulse-web', '/tmp/pulse-api']) {
      await page.evaluate((f) => {
        (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = f;
      }, folder);
      await trigger.click();
      await panel.getByTestId('add-repository').click();
    }
    await trigger.click();
    await expect(panel.getByTestId('repository-row')).toHaveText([/demo-repo/, /pulse-web/, /pulse-api/]);
    await expect(panel.getByTestId('dependency-order')).toHaveCount(0);

    await panel.getByRole('button', { name: 'Manage workspaces' }).click();
    const row = (name: string) =>
      panel.getByTestId('repository-row').filter({ has: page.locator('.ws-row-name', { hasText: name }) });

    // pulse-web depends on pulse-api.
    await row('pulse-web').getByTestId('edit-dependencies').click();
    const editor = panel.getByTestId('dependency-editor');
    await editor.getByLabel('pulse-api').check();
    await editor.getByLabel('Role').fill('frontend');
    await editor.getByTestId('save-dependencies').click();
    await expect(editor).toHaveCount(0);
    await expect(row('pulse-web')).toContainText('depends on pulse-api');
    await expect(row('pulse-web')).toContainText('frontend');
    await expect(panel.getByTestId('dependency-order')).toHaveText('Order: demo-repo + pulse-api → pulse-web');

    // pulse-api cannot depend back on pulse-web (would be a cycle).
    await row('pulse-api').getByTestId('edit-dependencies').click();
    await expect(editor.getByLabel('pulse-web')).toBeDisabled();
    await editor.getByLabel('demo-repo').check();
    await editor.getByTestId('save-dependencies').click();
    await expect(panel.getByTestId('dependency-order')).toHaveText('Order: demo-repo → pulse-api → pulse-web');

    expect(tracker.errors).toEqual([]);
  });

  test('shows every repository in the explorer, search and source control', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    // Add a second repository, then focus the first one again.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await trigger.click();
    await panel.getByTestId('repository-row').filter({ hasText: 'demo-repo' }).getByRole('menuitem').click();
    // The unfocused repository still shows its own branch and changes.
    await trigger.click();
    await expect(panel.getByTestId('repository-row').filter({ hasText: 'pulse-api' })).toContainText(
      'develop',
    );
    await expect(panel.getByTestId('repository-row').filter({ hasText: 'pulse-api' })).toContainText(
      '2 changes',
    );
    await page.keyboard.press('Escape');

    // Explorer: one root per repository; the other repository browses read-only.
    const roots = page.getByTestId('explorer-repo-root');
    await expect(roots).toHaveCount(2);
    const apiRoot = roots.filter({ hasText: 'pulse-api' });
    await expect(apiRoot).toContainText('develop · 2 changes');
    await apiRoot.click();
    await page.getByTestId('repo-tree-node').filter({ hasText: 'routes' }).click();
    await expect(page.getByTestId('repo-tree-node').filter({ hasText: 'api.php' })).toBeVisible();

    // Search covers all repositories and labels each match.
    await page.getByRole('button', { name: 'Search', exact: true }).click();
    await expect(page.getByTestId('search-all-repos')).toHaveClass(/active/);
    await page.getByPlaceholder('Search files...').fill('login');
    await page.getByPlaceholder('Search files...').press('Enter');
    await expect(page.locator('.match-row')).toHaveCount(2);
    await expect(page.locator('.match-row .repo-tag')).toHaveText(['demo-repo', 'pulse-api']);

    // Source control lists each repository with its branch and changes.
    await page.getByRole('button', { name: 'Source Control' }).click();
    const repoList = page.getByTestId('git-repo-list');
    await expect(repoList).toContainText('pulse-api');
    await expect(repoList).toContainText('develop · 2 changes');

    // Each repository lists its own agent worktrees; only clean, unused ones can go.
    const wts = repoList.getByTestId('repo-worktree');
    await expect(wts).toHaveCount(2);
    const dirtyWt = wts.filter({ hasText: 'nostd/agent-bbbb2222' });
    await expect(dirtyWt).toContainText('dirty');
    await expect(dirtyWt.getByTestId('repo-worktree-remove')).toBeDisabled();
    const cleanWt = wts.filter({ hasText: 'nostd/agent-aaaa1111' });
    await expect(cleanWt).toContainText('clean');
    await cleanWt.getByTestId('repo-worktree-remove').click();
    await page.locator('.confirm-dialog').getByRole('button', { name: 'Remove' }).click();
    await expect(wts).toHaveCount(1);
    await expect(wts).toContainText('nostd/agent-bbbb2222');

    expect(tracker.errors).toEqual([]);
  });

  test('explorer creates files and folders from a single New menu', async ({ page }) => {
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    const newBtn = page.getByTestId('explorer-new');
    await newBtn.click();
    await expect(page.getByRole('menuitem', { name: 'File' })).toBeVisible();
    await page.getByRole('menuitem', { name: 'Folder' }).click();
    await expect(page.getByRole('menu')).toHaveCount(0);
    await expect(page.locator('.new-file-input')).toHaveAttribute('placeholder', 'e.g. src/components');

    await newBtn.click();
    await page.getByRole('menuitem', { name: 'File' }).click();
    await expect(page.locator('.new-file-input')).toHaveAttribute('placeholder', 'e.g. src/notes.md');
  });

  test('starts an agent session in another repository of the workspace and tags it', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    // Workspace with demo-repo (focused) and pulse-api.
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await trigger.click();
    await panel.getByTestId('repository-row').filter({ hasText: 'demo-repo' }).getByRole('menuitem').click();

    await expect(page.getByTestId('explorer-repo-root')).toHaveCount(2);
    await page.getByRole('tab', { name: 'Agents' }).click();
    const sidebar = page.locator('aside', { has: page.getByRole('button', { name: '+ New agent session' }) });
    const scope = sidebar.getByTestId('agent-repo-scope');
    await expect(scope.locator('option')).toHaveText(['demo-repo (focused)', 'pulse-api']);
    await scope.selectOption({ label: 'pulse-api' });
    await sidebar.getByRole('button', { name: '+ New agent session' }).click();
    const composer = page.getByPlaceholder('Ask anything about this project...');
    await composer.fill('add a login endpoint');
    await page.getByRole('button', { name: '↑' }).click();

    // The backend is asked for that repository, and the session is tagged with it.
    await expect(sidebar.getByTestId('session-repo-tag').first()).toHaveText('pulse-api');
    const startArgs = await page.evaluate(() => {
      const calls = (
        window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string; args: Record<string, unknown> }> } }
      ).__NOSTD_E2E__.invokedCommands.filter((c) => c.cmd === 'agent_start_acp_session');
      return calls[calls.length - 1]?.args;
    });
    expect(startArgs?.repoId).toBe('w-/tmp/pulse-api');

    // The session is listed under its workspace group, which can collapse and
    // start another session in the same workspace.
    const group = sidebar.getByTestId('session-group');
    await expect(group).toHaveCount(1);
    const head = group.locator('.session-group-head');
    await expect(head).toContainText('1');
    await head.click();
    await expect(group.locator('.session-row')).toHaveCount(0);
    await head.click();
    await expect(group.locator('.session-row')).toHaveCount(1);
    await group.getByTestId('session-group-new').click();
    await expect(page.getByPlaceholder('Ask anything about this project...')).toBeVisible();

    // The "…" menu pins the group, reveals its folder by session id, and ends
    // its sessions only after a second click.
    const menuBtn = group.getByTestId('session-group-menu');
    await menuBtn.click();
    await group.getByRole('menuitem', { name: 'Pin to top' }).click();
    await expect(group.getByRole('img', { name: 'Pinned' })).toBeVisible();
    await menuBtn.click();
    await group.getByRole('menuitem', { name: /Reveal in Finder|Show in/ }).click();
    const revealArgs = await page.evaluate(() => {
      const calls = (
        window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string; args: Record<string, unknown> }> } }
      ).__NOSTD_E2E__.invokedCommands.filter((c) => c.cmd === 'agent_reveal_session_folder');
      return calls[calls.length - 1]?.args;
    });
    expect(typeof revealArgs?.sessionId).toBe('string');
    await menuBtn.click();
    const endAll = group.getByTestId('session-group-end-all');
    await endAll.click();
    await expect(endAll).toHaveText(/Click again to end 1/);
    await expect(sidebar.locator('.session-row')).toHaveCount(1);
    await endAll.click();
    await expect(sidebar.locator('.session-row')).toHaveCount(0);

    expect(tracker.errors).toEqual([]);
  });
  test('plans a workspace task in dependency order and starts sessions layer by layer', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    // demo-repo + pulse-api + pulse-web, where pulse-web depends on pulse-api.
    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    for (const folder of ['/tmp/pulse-api', '/tmp/pulse-web']) {
      await page.evaluate((f) => {
        (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = f;
      }, folder);
      await trigger.click();
      await panel.getByTestId('add-repository').click();
    }
    await trigger.click();
    await panel.getByRole('button', { name: 'Manage workspaces' }).click();
    await panel
      .getByTestId('repository-row')
      .filter({ has: page.locator('.ws-row-name', { hasText: 'pulse-web' }) })
      .getByTestId('edit-dependencies')
      .click();
    await panel.getByTestId('dependency-editor').getByLabel('pulse-api').check();
    await panel.getByTestId('save-dependencies').click();
    await expect(panel.getByTestId('dependency-order')).toHaveText('Order: demo-repo + pulse-api → pulse-web');
    await page.keyboard.press('Escape');

    await page.getByRole('tab', { name: 'Agents' }).click();
    const tasks = page.getByTestId('workspace-tasks');
    await tasks.getByTestId('workspace-task-new').click();
    const compose = tasks.getByTestId('workspace-task-compose');
    await compose.getByLabel('Workspace task').fill('slow: rename userId to accountId');
    await expect(compose.getByRole('checkbox')).toHaveCount(3);
    await compose.getByRole('button', { name: 'Plan' }).click();
    await expect(compose.getByTestId('workspace-task-plan').locator('li')).toHaveText([
      /Step 1\s*demo-repo, pulse-api/,
      /Step 2\s*pulse-web/,
    ]);

    const starts = () =>
      page.evaluate(() =>
        (
          window as unknown as {
            __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string; args: Record<string, unknown> }> };
          }
        ).__NOSTD_E2E__.invokedCommands
          .filter((c) => c.cmd === 'agent_start_acp_session')
          .map((c) => ({ repoId: c.args.repoId, isolate: c.args.isolate })),
      );
    expect(await starts()).toEqual([]);

    await compose.getByTestId('workspace-task-confirm').click();
    const task = tasks.getByTestId('workspace-task');
    await expect(task).toHaveCount(1);
    const repoRow = (name: string) => task.locator('.wt-task-repo', { hasText: name });
    await expect(repoRow('demo-repo')).toContainText('Running');
    await expect(repoRow('pulse-api')).toContainText('Running');
    await expect(repoRow('pulse-web')).toContainText('Pending');
    // Only the first layer started, each in its own isolated worktree.
    expect(await starts()).toEqual([
      { repoId: expect.any(String), isolate: true },
      { repoId: 'w-/tmp/pulse-api', isolate: true },
    ]);
    const prompts = await page.evaluate(
      () => (window as unknown as { __nostdSentPrompts: Array<{ prompt: string }> }).__nostdSentPrompts,
    );
    expect(prompts.map((p) => p.prompt).join('\n')).toContain(
      'Your repository: pulse-api. Only change files in this repository.',
    );
    expect(prompts[0].prompt).toContain('Shared task:\nslow: rename userId to accountId');
    expect(prompts.some((p) => p.prompt.includes('Repositories that depend on it: pulse-web'))).toBe(true);

    // Finish both turns: the dependent layer starts next.
    await page.evaluate(() => {
      const w = window as unknown as { __nostdFinishPrompt: (sid: string) => boolean };
      for (let i = 0; i < 20; i++) w.__nostdFinishPrompt(`sess-e2e-${i}`);
    });
    await expect(repoRow('demo-repo')).toContainText('Done');
    await expect(repoRow('pulse-web')).toContainText('Running');
    await expect.poll(async () => (await starts()).length).toBe(3);
    expect((await starts())[2]).toEqual({ repoId: 'w-/tmp/pulse-web', isolate: true });
    // No session was switched to auto-approve.
    const autoApprove = await page.evaluate(() =>
      (
        window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string }> } }
      ).__NOSTD_E2E__.invokedCommands.some((c) => c.cmd === 'agent_set_approval_mode'),
    );
    expect(autoApprove).toBe(false);
    await expect(repoRow('pulse-web').getByRole('button', { name: 'Open' })).toBeVisible();

    // W9: combined review grouped by repository in dependency order.
    await task.getByTestId('workspace-review-toggle').click();
    const review = task.getByTestId('workspace-review');
    const reviewRows = review.getByTestId('workspace-review-repo');
    await expect(reviewRows).toHaveCount(3);
    await expect(reviewRows.nth(0)).toContainText('demo-repo');
    await expect(reviewRows.nth(0)).toContainText('No changes');
    await expect(reviewRows.nth(1)).toContainText('pulse-api');
    await expect(reviewRows.nth(1).getByTestId('workspace-review-stat')).toHaveText('2 files · +5 −2');
    await expect(reviewRows.nth(2)).toContainText('pulse-web');
    await expect(review.getByTestId('workspace-review-total')).toHaveText('4 files · +10 −4');
    await expect(reviewRows.nth(1).getByTestId('workspace-review-validation')).toHaveText(
      'Checks: no check configured',
    );
    await reviewRows.nth(1).getByRole('button', { name: 'pulse-api' }).click();
    await expect(reviewRows.nth(1)).toContainText('pulse-api/src/user.ts');
    // Nothing was committed or published by opening the review.
    const writes = await page.evaluate(() =>
      (
        window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string }> } }
      ).__NOSTD_E2E__.invokedCommands.filter((c) => c.cmd === 'agent_review_commit' || c.cmd === 'agent_review_publish').length,
    );
    expect(writes).toBe(0);

    // Integration review: one more session, not isolated, still asking for approvals.
    await review.getByTestId('workspace-review-integration').click();
    await expect.poll(async () => (await starts()).length).toBe(4);
    expect((await starts())[3].isolate).toBe(false);
    const integrationPrompt = await page.evaluate(() => {
      const p = (window as unknown as { __nostdSentPrompts: Array<{ prompt: string }> }).__nostdSentPrompts;
      return p[p.length - 1].prompt;
    });
    expect(integrationPrompt).toContain('READ-ONLY CROSS-REPOSITORY INTEGRATION REVIEW');
    expect(integrationPrompt).toContain('pulse-api/src/user.ts +4 -2');
    expect(
      await page.evaluate(() =>
        (
          window as unknown as { __NOSTD_E2E__: { invokedCommands: Array<{ cmd: string }> } }
        ).__NOSTD_E2E__.invokedCommands.some((c) => c.cmd === 'agent_set_approval_mode'),
      ),
    ).toBe(false);

    expect(tracker.errors).toEqual([]);
  });

  test('aggregates GitHub and server status per repository in the Ops overview', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    // The opened folder's workspace: its server binding is listed with the repository.
    await page.getByRole('tab', { name: 'Ops' }).click();
    const section = page.getByTestId('workspace-ops');
    await expect(section.getByTestId('workspace-ops-repo')).toHaveCount(1);
    await expect(section.getByTestId('workspace-ops-servers')).toContainText('staging-app · staging');

    // A workspace with one GitHub repository and one without a GitHub remote.
    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-api';
    });
    await trigger.click();
    await panel.getByTestId('create-workspace').click();
    await panel.getByTestId('new-workspace-name').fill('PULSE Engineering');
    await panel.getByRole('button', { name: 'Create' }).click();
    await page.evaluate(() => {
      (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = '/tmp/pulse-web';
    });
    await trigger.click();
    await panel.getByTestId('add-repository').click();
    await page.keyboard.press('Escape');

    await page.getByRole('tab', { name: 'Ops' }).click();
    const rows = section.getByTestId('workspace-ops-repo');
    await expect(rows).toHaveCount(2);
    const api = rows.filter({ hasText: 'pulse-api' });
    await expect(api).toContainText('acme/pulse-api');
    await expect(api.getByTestId('workspace-ops-pulls')).toHaveText('1 open PRs');
    // GitHub counts the open PR as an issue; the overview does not.
    await expect(api.getByTestId('workspace-ops-issues')).toHaveText('0 open issues');
    await expect(api).toContainText('CI');
    await expect(rows.filter({ hasText: 'pulse-web' }).getByTestId('workspace-ops-note')).toHaveText(
      'No GitHub remote',
    );

    // Refresh re-resolves each repository once; nothing polls in between.
    const calls = () =>
      page.evaluate(() => (window as unknown as { __repoSlugCalls?: string[] }).__repoSlugCalls?.length ?? 0);
    const before = await calls();
    await section.getByTestId('workspace-ops-refresh').click();
    await expect(section.getByTestId('workspace-ops-refresh')).toHaveText('Refresh');
    expect(await calls()).toBe(before + 2);

    expect(tracker.errors).toEqual([]);
  });
  test('sequences a release plan by dependency layer and runs nothing without confirmation', async ({
    page,
  }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');

    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    for (const folder of ['/tmp/rel-app', '/tmp/rel-api']) {
      await page.evaluate((f) => {
        (window as unknown as { __nextPickedFolder: string }).__nextPickedFolder = f;
      }, folder);
      await trigger.click();
      await panel.getByTestId('add-repository').click();
    }
    await trigger.click();
    await panel.getByRole('button', { name: 'Manage workspaces' }).click();
    const row = (name: string) =>
      panel.getByTestId('repository-row').filter({ has: page.locator('.ws-row-name', { hasText: name }) });
    await row('rel-app').getByTestId('edit-dependencies').click();
    const editor = panel.getByTestId('dependency-editor');
    await editor.getByLabel('rel-api').check();
    await editor.getByTestId('save-dependencies').click();
    await expect(editor).toHaveCount(0);
    await page.keyboard.press('Escape');

    await page.getByRole('tab', { name: 'Ops' }).click();
    const rel = page.getByTestId('workspace-release');
    await rel.getByTestId('release-new').click();
    await rel.getByTestId('release-name').fill('v2.1');
    const draft = (name: string) => rel.locator(`[data-testid="release-draft"][data-repo="${name}"]`);
    await draft('demo-repo').getByRole('checkbox').uncheck();
    await draft('rel-app').getByTestId('release-label').fill('Publish app store build');
    await draft('rel-api').getByTestId('release-kind').selectOption('dispatch-workflow');
    await expect(draft('rel-api').getByTestId('release-workflow')).toHaveValue('501');
    await draft('rel-api').getByTestId('release-env').fill('staging');
    await rel.getByTestId('release-create').click();

    const step = (name: string) => rel.locator(`[data-testid="release-step"][data-repo="${name}"]`);
    await expect(rel.getByTestId('release-step')).toHaveCount(2);
    // Dependency order: rel-api first, rel-app locked behind it.
    await expect(rel.getByTestId('release-step').first()).toHaveAttribute('data-repo', 'rel-api');
    await expect(rel.getByTestId('release-locked')).toHaveCount(1);
    await expect(step('rel-app').getByTestId('release-mark-done')).toHaveCount(0);

    const calls = () =>
      page.evaluate(() => {
        const w = window as unknown as { __releaseRunCalls?: string[]; __dispatchCalls?: string[] };
        return { run: w.__releaseRunCalls ?? [], dispatch: w.__dispatchCalls ?? [] };
      });

    // Run opens a confirmation naming repository, action and target; cancel invokes nothing.
    await step('rel-api').getByTestId('release-run').click();
    const confirm = rel.getByTestId('release-confirm');
    await expect(confirm.getByTestId('release-confirm-text')).toHaveText(
      'Dispatch "Deploy" in rel-api (acme/rel-api) on ref main to environment staging?',
    );
    expect(await calls()).toEqual({ run: [], dispatch: [] });
    await confirm.getByTestId('release-confirm-cancel').click();
    await expect(confirm).toHaveCount(0);
    expect(await calls()).toEqual({ run: [], dispatch: [] });

    // Confirmed: exactly one dispatch.
    await step('rel-api').getByTestId('release-run').click();
    await confirm.getByTestId('release-confirm-ok').click();
    await expect(step('rel-api')).toHaveAttribute('data-status', 'running');
    expect(await calls()).toEqual({ run: ['w-/tmp/rel-api'], dispatch: ['501@main'] });
    await expect(step('rel-app').getByTestId('release-mark-done')).toHaveCount(0);

    // Status is read back from the workflow run.
    await step('rel-api').getByTestId('release-check').click();
    await expect(step('rel-api')).toHaveAttribute('data-status', 'succeeded');
    await expect(rel.getByTestId('release-locked')).toHaveCount(0);

    // Unlocked manual step: marked done with confirmation; still no extra dispatch.
    await step('rel-app').getByTestId('release-mark-done').click();
    await confirm.getByTestId('release-mark-link').fill('https://example.com/build/1');
    await confirm.getByTestId('release-confirm-ok').click();
    await expect(step('rel-app')).toHaveAttribute('data-status', 'succeeded');
    expect((await calls()).dispatch).toEqual(['501@main']);

    expect(tracker.errors).toEqual([]);
  });

  test('exports, imports with confirmation and creates a workspace from a template', async ({ page }) => {
    const tracker = trackPageErrors(page);
    await installTauriMock(page, { openWorkspace: true });
    await page.goto('/');
    const pick = (v: string | null) =>
      page.evaluate((x) => {
        (window as unknown as { __nextPickedFolder: string | null }).__nextPickedFolder = x;
      }, v);

    const trigger = page.getByTestId('workspace-switcher');
    const panel = page.getByTestId('workspace-panel');
    await expect(trigger).toContainText('demo-repo');

    // Export writes into the picked parent folder.
    await trigger.click();
    await pick('/Users/e2e');
    await panel.getByTestId('export-workspace').click();
    await expect(panel.getByTestId('portability-message')).toContainText(
      '/Users/e2e/.nostd/workspace.json (1 repositories)',
    );

    // Import shows every repository with its status; nothing is created until confirmed.
    await pick('/tmp/shared/.nostd/workspace.json');
    await panel.getByTestId('import-workspace').click();
    const previewBox = panel.getByTestId('import-preview');
    await expect(previewBox.getByTestId('import-repo')).toHaveText([/api.*Found/, /web.*Found/, /docs.*Missing/]);
    await expect(previewBox).toContainText('1 not found and will be skipped');
    const structureCalls = () =>
      page.evaluate(() => (window as unknown as { __structureCalls?: unknown[] }).__structureCalls ?? []);
    expect(await structureCalls()).toEqual([]);
    await previewBox.getByTestId('confirm-import').click();
    await expect(trigger).toContainText('Shared Platform');
    expect(await structureCalls()).toHaveLength(1);
    await trigger.click();
    await expect(panel.getByTestId('repository-row')).toHaveText([/api/, /web/]);
    await expect(panel.getByTestId('repository-depends-on')).toContainText('depends on api');

    // Save as template, then create a new workspace from it by locating folders.
    await panel.getByTestId('save-template').click();
    await expect(panel.getByTestId('portability-message')).toContainText('Saved template "Shared Platform"');
    await panel.getByTestId('template-row').getByRole('button', { name: /Shared Platform/ }).click();
    const form = panel.getByTestId('template-form');
    await expect(form.getByTestId('template-repo')).toHaveText([/api.*Not located/, /web.*Not located/]);
    await expect(form.getByTestId('create-from-template')).toBeDisabled();
    await form.getByLabel('Workspace name').fill('Staging copy');
    await pick('/tmp/copy/api');
    await form.getByTestId('locate-repo').nth(0).click();
    await pick('/tmp/copy/web');
    await form.getByTestId('locate-repo').nth(1).click();
    await form.getByTestId('create-from-template').click();
    await expect(trigger).toContainText('Staging copy');
    const last = (await structureCalls()).at(-1) as { locations: unknown[] };
    expect(last.locations).toEqual([
      { id: 'api', path: '/tmp/copy/api' },
      { id: 'web', path: '/tmp/copy/web' },
    ]);
    await trigger.click();
    await expect(panel.getByTestId('repository-depends-on')).toContainText('depends on api');

    tracker.assertClean();
  });
});
