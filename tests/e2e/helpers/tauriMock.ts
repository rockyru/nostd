import { expect, type Page } from '@playwright/test';

export interface TauriMockOptions {
  /** Open the default fixture workspace automatically via lastWorkspacePath. */
  openWorkspace?: boolean;
  /** Initial app theme. */
  theme?: 'dark' | 'light';
  /** Add a failed CI run (#43) with one failed job whose log contains a fake token. */
  failedCiRun?: boolean;
}

export interface PageErrorTracker {
  errors: string[];
  assertClean: () => void;
}

export function trackPageErrors(page: Page): PageErrorTracker {
  const errors: string[] = [];
  page.on('pageerror', (err) => {
    errors.push(`pageerror: ${err.message}`);
  });
  page.on('console', (msg) => {
    if (msg.type() === 'error') {
      errors.push(`console.error: ${msg.text()}`);
    }
  });
  return {
    errors,
    assertClean() {
      expect(errors, `Unexpected browser errors:\n${errors.join('\n')}`).toEqual([]);
    },
  };
}

export async function installTauriMock(
  page: Page,
  options: TauriMockOptions = {},
): Promise<void> {
  const openWorkspace = options.openWorkspace ?? true;
  const theme = options.theme ?? 'dark';
  const failedCiRun = options.failedCiRun ?? false;

  await page.addInitScript(
    ({ openWorkspace: autoOpen, initialTheme, failedCiRun: withFailedRun }) => {
      const workspacePath = '/Users/e2e/demo-repo';
      const workspaceId = 'ws-e2e-1';
      let nextCbId = 1;
      let nextListenerId = 1;
      let nextSessionSeq = 1;
      let nextEventSeq = 1;

      const callbacks = new Map<number, (data: unknown) => void>();
      const eventListeners = new Map<string, Map<number, number>>();

      const settings = {
        theme: initialTheme,
        editorFontSize: 13,
        terminalFontSize: 12,
        showTerminal: false,
        sidebarPanel: 'explorer',
        lastWorkspacePath: autoOpen ? workspacePath : null,
        terminalTheme: 'match',
        agentWorkflow: {
          enabled: true,
          profile: 'balanced',
          antigravityPreferOrchestrator: true,
          antigravityModelHint: 'orchestrator',
          claudeSubagentHints: true,
          claudeFallbackModel: null,
          adaptiveEffort: true,
          httpMaxHistoryMessages: 20,
          httpConciseSystemPrompt: true,
          compactSuggestPct: 75,
        },
      };

      const files: Record<string, string> = {
        'README.md': '# Demo Repo\n\nMock workspace for Playwright E2E.\n',
        'src/main.ts': 'export function greet(name: string): string {\n  return `Hello ${name}`;\n}\n',
      };

      const treeByDir: Record<string, Array<{ name: string; relativePath: string; isDir: boolean; isSymlink: boolean; sizeBytes: number | null }>> = {
        '': [
          { name: 'src', relativePath: 'src', isDir: true, isSymlink: false, sizeBytes: null },
          { name: 'README.md', relativePath: 'README.md', isDir: false, isSymlink: false, sizeBytes: 48 },
        ],
        src: [
          { name: 'main.ts', relativePath: 'src/main.ts', isDir: false, isSymlink: false, sizeBytes: 72 },
        ],
      };

      const providers = [
        {
          provider: 'claude-terminal',
          displayName: 'Anthropic Claude Code',
          transport: 'interactive-pty',
          billingMode: 'subscription',
          installed: true,
          enabled: true,
          binaryPath: '/usr/local/bin/claude',
          disabledReason: null,
          complianceNote: 'Official claude CLI',
        },
        {
          provider: 'codex',
          displayName: 'OpenAI Codex (App Server)',
          transport: 'codex-app-server',
          billingMode: 'subscription',
          installed: true,
          enabled: true,
          binaryPath: '/opt/homebrew/bin/codex',
          disabledReason: null,
          complianceNote: 'Official codex app-server',
        },
        {
          provider: 'antigravity',
          displayName: 'Google Antigravity (ACP v1)',
          transport: 'acp-v1',
          billingMode: 'subscription',
          installed: false,
          enabled: false,
          binaryPath: null,
          disabledReason: '`agy` CLI not installed',
          complianceNote: 'Interactive ACP v1',
        },
        {
          provider: 'local',
          displayName: 'Ollama (Local)',
          transport: 'ollama-http',
          billingMode: 'local',
          installed: true,
          enabled: true,
          binaryPath: 'http://127.0.0.1:11434',
          disabledReason: null,
          complianceNote: 'Local loopback endpoint',
        },
        {
          provider: 'openrouter',
          displayName: 'OpenRouter (API)',
          transport: 'http-api',
          billingMode: 'api-metered',
          installed: true,
          enabled: true,
          binaryPath: 'key:keychain',
          disabledReason: null,
          complianceNote: 'Opt-in metered API billing',
        },
      ];

      let ollamaEndpoint = 'http://127.0.0.1:11434';
      const keyStatuses = [
        { provider: 'openrouter', configured: true, source: 'keychain', envVar: 'OPENROUTER_API_KEY' },
        { provider: 'openai-api', configured: false, source: 'none', envVar: 'OPENAI_API_KEY' },
        { provider: 'anthropic-api', configured: false, source: 'none', envVar: 'ANTHROPIC_API_KEY' },
      ];

      const sessions = new Map<
        string,
        {
          summary: {
            id: string;
            provider: string;
            billingMode: string;
            approvalMode: string;
            state: string;
            remoteSessionId: string;
            authMethods: string[];
            agentName: string;
            agentVersion: string | null;
            lastError: string | null;
            workdir: string;
          };
          events: Array<{ sequence: number; method: string; payload: unknown }>;
          pendingPromptResolve: ((res: unknown) => void) | null;
        }
      >();

      const emitEvent = (eventName: string, payload: unknown) => {
        const listeners = eventListeners.get(eventName);
        if (!listeners) return;
        for (const [id, cbId] of listeners.entries()) {
          const fn = callbacks.get(cbId);
          if (fn) {
            fn({ event: eventName, id, payload });
          }
        }
      };

      const invokedCommands: Array<{ cmd: string; args: unknown }> = [];

      // Test hook: finish a "slow" prompt's turn (end_turn) for a session.
      (window as unknown as { __nostdFinishPrompt: (sid: string) => boolean }).__nostdFinishPrompt = (sid) => {
        const sess = sessions.get(sid);
        const resolver = sess?.pendingPromptResolve;
        if (!sess || !resolver) return false;
        sess.pendingPromptResolve = null;
        sess.summary.state = 'ready';
        resolver({ sessionId: sid, state: 'ready', result: { stopReason: 'end_turn' } });
        return true;
      };
      // Test hook: end a "slow" prompt's turn as cancelled (the turn failed).
      (window as unknown as { __nostdCancelPrompt: (sid: string) => boolean }).__nostdCancelPrompt = (sid) => {
        const sess = sessions.get(sid);
        const resolver = sess?.pendingPromptResolve;
        if (!sess || !resolver) return false;
        sess.pendingPromptResolve = null;
        sess.summary.state = 'ready';
        resolver({ sessionId: sid, state: 'ready', result: { stopReason: 'cancelled' } });
        return true;
      };
      // Workspace tasks (W8), persisted in memory for the page.
      let orchSeq = 0;
      let releaseSeq = 0;
      type MockReleaseStep = Record<string, unknown> & { repoId: string; layer: number; kind: string; status: string };
      const releasePlans: Array<{ id: string; groupId: string; name: string; steps: MockReleaseStep[]; createdMs: number; updatedMs: number }> = [];
      const releaseWin = window as unknown as {
        __releaseRunCalls?: string[];
        __dispatchCalls?: string[];
        __releaseRuns?: Array<Record<string, unknown>>;
      };
      const releaseUnlocked = (steps: MockReleaseStep[], repoId: string) => {
        const st = steps.find((x) => x.repoId === repoId)!;
        return steps.filter((x) => x.layer < st.layer).every((x) => x.status === 'succeeded' || x.status === 'skipped');
      };
      const orchestrations: Array<{
        id: string;
        groupId: string;
        task: string;
        provider: string;
        profileId: string | null;
        releasedLayer: number;
        taskId?: string | null;
        repos: Array<{ repoId: string; layer: number; status: string; sessionId: string | null; taskRunId?: string | null }>;
        createdMs: number;
        updatedMs: number;
      }> = [];

      // Persistent tasks (SC-02), in memory for the page. Mirrors the Rust table.
      const taskNext: Record<string, string[]> = {
        backlog: ['ready', 'canceled'],
        ready: ['backlog', 'running', 'blocked', 'canceled'],
        running: ['awaiting_input', 'awaiting_approval', 'blocked', 'validating', 'reviewing', 'completed', 'failed', 'canceled'],
        awaiting_input: ['running', 'blocked', 'failed', 'canceled'],
        awaiting_approval: ['running', 'completed', 'blocked', 'failed', 'canceled'],
        blocked: ['ready', 'running', 'failed', 'canceled'],
        validating: ['running', 'reviewing', 'completed', 'failed', 'blocked', 'canceled'],
        reviewing: ['running', 'awaiting_approval', 'completed', 'failed', 'blocked', 'canceled'],
        completed: ['stale', 'canceled'],
        failed: ['ready', 'running', 'canceled'],
        canceled: ['backlog'],
        stale: ['ready', 'backlog', 'canceled'],
      };
      type MockTask = {
        id: string;
        workspaceId: string;
        stableKey: string;
        title: string;
        description: string;
        state: string;
        stateReason: string | null;
        primaryRepoId: string | null;
        repoIds: string[];
        deps: string[];
        runs: Array<Record<string, unknown> & { id: string; state: string }>;
        revision: number;
        createdMs: number;
        updatedMs: number;
        specId?: string | null;
        planId?: string | null;
        workflowMode?: string;
        stages?: Array<Record<string, unknown>>;
        outOfScope?: Record<string, string>;
      };
      const mockTasks: MockTask[] = [];

      // SC-03: stored review runs and approvals, in memory and mirrored to
      // sessionStorage so they survive a reload like the SQLite tables do.
      type MockReviewRun = Record<string, unknown> & { reviewSessionId: string; startedAt: number };
      type MockApproval = { id: string; runId: string; treeId: string; decision: string; decidedMs: number; consumedMs: number | null; targetRef: string | null };
      const REVIEW_MOCK_KEY = '__nostdMock.reviews';
      const reviewDb: { runs: MockReviewRun[]; approvals: MockApproval[] } = (() => {
        try {
          const v = JSON.parse(sessionStorage.getItem(REVIEW_MOCK_KEY) ?? 'null');
          if (v && Array.isArray(v.runs) && Array.isArray(v.approvals)) return v;
        } catch {
          // fall through
        }
        return { runs: [], approvals: [] };
      })();
      const saveReviewDb = () => sessionStorage.setItem(REVIEW_MOCK_KEY, JSON.stringify(reviewDb));
      (window as unknown as { __nostdReviewDb?: typeof reviewDb }).__nostdReviewDb = reviewDb;
      const reviewRecord = (run: MockReviewRun) => ({ run, taskRunId: null, findings: [] });
      let taskClock = 0;
      const taskSummary = (t: MockTask) => ({
        id: t.id,
        workspaceId: t.workspaceId,
        stableKey: t.stableKey,
        title: t.title,
        state: t.state,
        stateReason: t.stateReason,
        workflowMode: t.workflowMode ?? 'direct',
        primaryRepoId: t.primaryRepoId,
        repoIds: [...t.repoIds],
        revision: t.revision,
        updatedMs: t.updatedMs,
      });
      const taskRef = (t: MockTask) => ({ id: t.id, stableKey: t.stableKey, title: t.title, state: t.state });
      const taskDetail = (t: MockTask) => {
        const deps = t.deps.map((id) => mockTasks.find((x) => x.id === id)!).filter(Boolean);
        return {
          ...taskSummary(t),
          description: t.description,
          specId: t.specId ?? null,
          planId: t.planId ?? null,
          createdMs: t.createdMs,
          repos: t.repoIds.map((repoId) => ({ repoId, baseRef: null, outOfScopeReason: t.outOfScope?.[repoId] ?? null })),
          dependencies: deps.map(taskRef),
          dependents: mockTasks.filter((x) => x.deps.includes(t.id)).map(taskRef),
          blockedBy: deps.filter((d) => d.state !== 'completed').map((d) => d.stableKey),
          allowedTransitions: (taskNext[t.state] ?? []).filter((to) => {
            const active = t.runs.some((r) => r.state === 'running');
            if (to === 'running' && !active) return false;
            return !active || ['running', 'awaiting_input', 'awaiting_approval', 'validating', 'reviewing'].includes(to);
          }),
          runs: [...t.runs].reverse(),
          requirementKeys: [...((t as { requirementKeys?: string[] }).requirementKeys ?? [])],
        };
      };
      const findTask = (args: Record<string, unknown>) => {
        const t = mockTasks.find((x) => x.id === args.taskId && x.workspaceId === args.workspaceId);
        if (!t) throw { code: 'NOT_FOUND', message: `Path not found: Task ${String(args.taskId)}` };
        if (args.expectedRevision !== undefined && args.expectedRevision !== t.revision) {
          throw { code: 'CONFLICT', message: 'Conflict: The task changed; reload and retry' };
        }
        return t;
      };
      const touchTask = (t: MockTask) => {
        t.revision += 1;
        t.updatedMs = ++taskClock;
      };


      // Native specs (SC-04), in memory. Parses REQ/AC lines like the Rust parser (subset).
      type MockSpec = {
        id: string; workspaceId: string; homeRepoId: string; specKey: string; title: string; state: string;
        currentRevision: number; relDir: string; content: string; hash: string;
        revisions: Array<{ revision: number; file: string; sha256: string; parentRevision: number | null; createdMs: number; note: string }>;
        createdMs: number; updatedMs: number; sourceKind?: string;
        // SC-06: plan.md, approvals bound to hashes, drift reason.
        plan?: { id: string; revision: number; content: string; hash: string; state: string; stateReason: string | null; specRevisionHash: string; createdMs: number };
        approvals?: Array<Record<string, unknown> & { targetKind: string; fingerprint: string; supersededMs: number | null }>;
        staleReason?: string | null;
      };
      const mockSpecs: MockSpec[] = [];
      // SC-14 engineering memory (context.db) and task checkpoints.
      const mockMemory: Array<Record<string, unknown> & { id: string; status: string; kind: string; body: string }> = [];
      let memorySeq = 0;
      let approvalSeq = 0;
      const activeApproval = (sp: MockSpec, kind: string) =>
        (sp.approvals ?? []).find((a) => a.targetKind === kind && a.supersededMs === null && (kind === 'spec' || a.targetId === sp.plan?.id));
      const supersedeApprovals = (sp: MockSpec, kind: string, reason: string) => {
        for (const a of sp.approvals ?? []) {
          if (a.targetKind === kind && a.supersededMs === null) {
            a.supersededMs = Date.now();
            a.supersededReason = reason;
          }
        }
      };
      /** Mirrors storage::plans::reconcile_artifacts for the mock. */
      const reconcileSpec = (sp: MockSpec) => {
        const a = activeApproval(sp, 'spec');
        if (a && a.fingerprint !== sp.hash) supersedeApprovals(sp, 'spec', 'spec.md changed after approval');
        if (sp.state === 'approved' && !activeApproval(sp, 'spec')) {
          sp.state = 'clarifying';
          sp.staleReason = 'spec.md changed after approval';
        }
        const p = sp.plan;
        if (p && p.state !== 'stale' && p.state !== 'superseded' && p.specRevisionHash !== sp.hash) {
          supersedeApprovals(sp, 'plan', 'spec.md changed since this plan revision was written');
          p.state = 'stale';
          p.stateReason = 'spec.md changed since this plan revision was written';
        }
      };
      const mockPlan = (sp: MockSpec) =>
        sp.plan
          ? { id: sp.plan.id, specId: sp.id, revision: sp.plan.revision, contentHash: sp.plan.hash, specRevisionHash: sp.plan.specRevisionHash, state: sp.plan.state, stateReason: sp.plan.stateReason, createdMs: sp.plan.createdMs }
          : null;
      const mockGates = (t: MockTask) => {
        const mode = t.workflowMode ?? 'direct';
        if (mode === 'direct') return { mode, gates: [] };
        const sp = mockSpecs.find((x) => x.id === (mode === 'plan_first' ? mockSpecs.find((s) => s.plan?.id === t.planId)?.id : t.specId));
        const g = (key: string, label: string, met: boolean, detail: string) => ({ key, label, met, detail });
        const planOk = !!sp?.plan && sp.plan.state === 'approved' && !!activeApproval(sp, 'plan');
        const planGate = g('plan_approved', 'Plan approved for the current files', planOk,
          !sp?.plan ? 'No plan to check' : planOk ? `${sp.specKey} plan r${sp.plan.revision}: approved` : `${sp.specKey} plan r${sp.plan.revision}: ${sp.plan.stateReason ?? `state is ${sp.plan.state}`}`);
        if (mode === 'plan_first') return { mode, gates: [g('plan_linked', 'Plan linked', !!sp, sp ? 'A plan is linked' : 'Link a plan to this task'), planGate] };
        const specOk = !!sp && sp.state === 'approved' && activeApproval(sp, 'spec')?.fingerprint === sp.hash;
        const gates = [
          g('spec_linked', 'Spec linked', !!sp, sp ? 'A spec is linked' : 'Link a spec to this task'),
          g('spec_approved', 'Spec approved for the current files', specOk, !sp ? 'No spec to check' : specOk ? `${sp.specKey} approved` : `${sp.specKey} is ${sp.state.replace('_', ' ')}`),
          planGate,
        ];
        if (mode === 'spec_full') gates.push(g('no_blocking_questions', 'No blocking questions open', !!sp, sp ? 'No blocking questions' : 'No spec to check'));
        return { mode, gates };
      };
      // Spec Kit discovery (SC-05): one repo with two features, one without spec.md.
      const speckitFile = (dir: string, name: string, sha: string) => ({
        name, relPath: `${dir}/${name}`, sizeBytes: 100, sha256: sha, status: 'ok',
      });
      const speckitSpecMd = '# Feature Specification: User login\n\n- **FR-001**: System MUST allow login.\n- **SC-001**: 95% succeed.\n';
      const speckitDiscovery = () => ({
        repoId: 'repo-1', specifyDir: true, scriptsDir: true, templatesDir: true,
        constitution: { sizeBytes: 120, sha256: 'c0'.repeat(32), status: 'ok' },
        featureJson: { sizeBytes: 50, valid: true, featureDirectory: 'specs/001-user-login', resolvedRelDir: 'specs/001-user-login', featureDirectoryValid: true, unknownFields: [] },
        integrationJson: null, bugs: [], assessments: [], specsDir: true,
        features: [
          { name: '001-user-login', relDir: 'specs/001-user-login', verdict: 'supported', active: true, otherFiles: [], diagnostics: [],
            files: ['spec.md', 'plan.md', 'tasks.md'].map((n, i) => speckitFile('specs/001-user-login', n, String(i + 1).repeat(64))) },
          { name: '002-plan-only', relDir: 'specs/002-plan-only', verdict: 'partial', active: false, otherFiles: [], diagnostics: [],
            files: [speckitFile('specs/002-plan-only', 'plan.md', '9'.repeat(64))] },
        ],
        skippedSymlinks: [], truncated: false, cli: { status: 'not_installed', output: null }, verdict: 'supported',
        diagnostics: [],
      });
      const specNext: Record<string, string[]> = {
        draft: ['clarifying', 'awaiting_approval', 'archived'],
        clarifying: ['draft', 'awaiting_approval', 'archived'],
        awaiting_approval: ['draft', 'clarifying', 'archived'],
        approved: ['superseded', 'archived'],
        superseded: ['archived'],
        archived: ['draft'],
      };
      const specHash = (t: string) => {
        let h = 0;
        for (let i = 0; i < t.length; i++) h = (h * 31 + t.charCodeAt(i)) >>> 0;
        return h.toString(16).padStart(8, '0').repeat(8);
      };
      const specParse = (t: string) => {
        const requirements: Array<{ key: string; text: string; line: number }> = [];
        const acceptanceCriteria: Array<{ key: string; requirementKey: string | null; text: string; mandatory: boolean; line: number }> = [];
        t.split(/\r?\n/).forEach((l, i) => {
          let m = /^[-*+] (REQ-\d{3,6}):(.*)$/.exec(l);
          if (m) requirements.push({ key: m[1], text: m[2].trim(), line: i + 1 });
          m = /^[-*+] (AC-\d{3,6})\s*(?:\((REQ-\d{3,6})\))?:(.*)$/.exec(l);
          if (m) acceptanceCriteria.push({ key: m[1], requirementKey: m[2] ?? null, text: m[3].trim(), mandatory: true, line: i + 1 });
        });
        return { requirements, acceptanceCriteria };
      };
      const specSummary = (sp: MockSpec) => ({
        id: sp.id, workspaceId: sp.workspaceId, homeRepoId: sp.homeRepoId, specKey: sp.specKey, title: sp.title,
        state: sp.state, currentRevision: sp.currentRevision, relDir: sp.relDir, archived: sp.state === 'archived',
        missing: false, requirementCount: specParse(sp.content).requirements.length, openQuestionCount: 0,
        createdMs: sp.createdMs, updatedMs: sp.updatedMs, sourceKind: sp.sourceKind ?? 'native',
      });
      const specDetail = (sp: MockSpec) => ({
        ...specSummary(sp),
        homeRepoName: 'demo-repo',
        files: [
          { file: 'spec.md', content: sp.content, hash: sp.hash, sizeBytes: sp.content.length, utf8: true },
          ...(sp.plan ? [{ file: 'plan.md', content: sp.plan.content, hash: sp.plan.hash, sizeBytes: sp.plan.content.length, utf8: true }] : []),
        ],
        plan: mockPlan(sp),
        approvals: [...(sp.approvals ?? [])].reverse(),
        staleReason: sp.state === 'approved' ? null : (sp.staleReason ?? null),
        sections: [],
        ...specParse(sp.content),
        clarifications: [],
        diagnostics: [],
        revisions: [...sp.revisions].reverse(),
        allowedTransitions: sp.sourceKind === 'speckit' ? (sp.state === 'archived' ? ['draft'] : ['archived']) : specNext[sp.state] ?? [],
        linkedTasks: [],
        ...(sp.sourceKind === 'speckit'
          ? {
              requirements: [{ key: 'FR-001', text: '- **FR-001**: System MUST allow login.', line: 0 }],
              acceptanceCriteria: [{ key: 'SC-001', requirementKey: null, text: '- **SC-001**: 95% succeed.', mandatory: true, line: 0 }],
              speckit: { changedOnDisk: false, files: [] },
            }
          : { speckit: null }),
      });
      const findSpec = (args: Record<string, unknown>) => {
        const sp = mockSpecs.find((x) => x.id === args.specId && x.workspaceId === args.workspaceId);
        if (!sp) throw { code: 'NOT_FOUND', message: `Path not found: Specification ${String(args.specId)}` };
        return sp;
      };
      let groupClock = 0;
      const templates: Array<{
        id: string;
        name: string;
        createdMs: number;
        repositories: Array<{ id: string; name: string; role: string | null; defaultBranch: string | null; dependsOn: string[] }>;
      }> = [];
      // Worktrees per repository path (W6); only the second repository has agent worktrees.
      const repoWorktreeState: Record<string, Array<Record<string, unknown>>> = {
        '/tmp/pulse-api': [
          { path: '/tmp/pulse-api', branch: 'develop', isMain: true, isAgent: false, inUse: false, isDirty: true },
          { path: '/tmp/pulse-api-wt-nostd-agent-aaaa1111', branch: 'nostd/agent-aaaa1111', isMain: false, isAgent: true, inUse: false, isDirty: false },
          { path: '/tmp/pulse-api-wt-nostd-agent-bbbb2222', branch: 'nostd/agent-bbbb2222', isMain: false, isAgent: true, inUse: false, isDirty: true },
        ],
      };
      const workspaceGroups: Array<{
        id: string;
        name: string;
        activeRepoId: string | null;
        lastOpenedMs: number;
        repos: Array<{ workspaceId: string; name: string; canonicalPath: string; role: null }>;
      }> = [];

      const invoke = async (cmd: string, args: Record<string, unknown> = {}) => {
        invokedCommands.push({ cmd, args });

        switch (cmd) {
          case 'plugin:event|listen': {
            const eventName = String(args.event ?? '');
            const cbId = Number(args.handler ?? 0);
            const id = nextListenerId++;
            if (!eventListeners.has(eventName)) {
              eventListeners.set(eventName, new Map());
            }
            eventListeners.get(eventName)!.set(id, cbId);
            return id;
          }
          case 'plugin:event|unlisten': {
            const eventName = String(args.event ?? '');
            const id = Number(args.eventId ?? 0);
            eventListeners.get(eventName)?.delete(id);
            return null;
          }
          case 'detect_external_editors':
            return [
              { id: 'vs-code', name: 'Visual Studio Code', appPath: '/Applications/Visual Studio Code.app', available: true },
              { id: 'zed', name: 'Zed', appPath: '/Applications/Zed.app', available: false },
            ];
          case 'get_app_settings':
            return { ...settings, agentWorkflow: { ...settings.agentWorkflow } };
          case 'update_app_settings': {
            const incoming = (args.settings ?? {}) as Record<string, unknown>;
            const nextWf =
              incoming.agentWorkflow && typeof incoming.agentWorkflow === 'object'
                ? { ...settings.agentWorkflow, ...(incoming.agentWorkflow as Record<string, unknown>) }
                : { ...settings.agentWorkflow };
            Object.assign(settings, incoming, { agentWorkflow: nextWf });
            return { ...settings, agentWorkflow: { ...settings.agentWorkflow } };
          }
          case 'project_config_load':
            return {
              schemaVersion: 1,
              projectName: 'demo-repo',
              repository: 'rockyru/nostd',
              environments: [],
              untrustedWarnings: [],
              agentWorkflow: null,
            };
          case 'project_config_export':
            return 'schema_version: 1\nproject:\n  name: "demo-repo"\nenvironments:\n  development:\n    type: local\n';
          case 'list_recent_workspaces':
            return autoOpen
              ? [
                  {
                    id: workspaceId,
                    canonicalPath: workspacePath,
                    name: 'demo-repo',
                    pinned: true,
                    lastOpenedMs: Date.now(),
                  },
                ]
              : [];
          case 'plugin:dialog|open':
            return (window as unknown as { __nextPickedFolder?: string | null }).__nextPickedFolder ?? null;
          case 'workspace_group_list':
            return structuredClone(workspaceGroups).sort((a, b) => b.lastOpenedMs - a.lastOpenedMs);
          case 'workspace_group_create': {
            const g = {
              id: `g-${workspaceGroups.length + 1}`,
              name: String(args.name ?? '').trim(),
              activeRepoId: null as string | null,
              lastOpenedMs: ++groupClock,
              repos: [] as Array<{
                workspaceId: string;
                name: string;
                canonicalPath: string;
                role: string | null;
                defaultBranch: string | null;
                dependsOn: string[];
              }>,
            };
            workspaceGroups.push(g);
            return structuredClone(g);
          }
          case 'workspace_group_add_repo': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            const path = String(args.path);
            const repoId = path === workspacePath ? workspaceId : `w-${path}`;
            if (!g.repos.some((r) => r.workspaceId === repoId)) {
              g.repos.push({ workspaceId: repoId, name: path.split('/').pop() ?? path, canonicalPath: path, role: null, defaultBranch: null, dependsOn: [] });
            }
            g.activeRepoId = repoId;
            g.lastOpenedMs = ++groupClock;
            return structuredClone(g);
          }
          case 'workspace_group_activate': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            if (args.workspaceId) g.activeRepoId = String(args.workspaceId);
            g.lastOpenedMs = ++groupClock;
            return structuredClone(g);
          }
          case 'workspace_orchestration_create': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            const pick = new Set(args.repoIds as string[]);
            const placed = new Set<string>();
            const repos: Array<{ repoId: string; layer: number; status: string; sessionId: string | null }> = [];
            let layer = 0;
            while (placed.size < g.repos.length) {
              const ready = g.repos.filter(
                (r) => !placed.has(r.workspaceId) && r.dependsOn.every((d) => placed.has(d)),
              );
              ready.forEach((r) => placed.add(r.workspaceId));
              const sel = ready.filter((r) => pick.has(r.workspaceId));
              sel.forEach((r) => repos.push({ repoId: r.workspaceId, layer, status: 'pending', sessionId: null }));
              if (sel.length) layer += 1;
            }
            const o = {
              id: `orch-${++orchSeq}`,
              groupId: g.id,
              task: String(args.task).trim(),
              provider: String(args.provider),
              profileId: (args.profileId as string | null) ?? null,
              releasedLayer: -1,
              taskId: (args.taskId as string | null) ?? null,
              repos,
              createdMs: orchSeq,
              updatedMs: orchSeq,
            };
            orchestrations.unshift(o);
            return structuredClone(o);
          }
          case 'workspace_release_create': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            const inputs = args.steps as Array<Record<string, unknown> & { repoId: string; kind: string }>;
            const placed = new Set<string>();
            const steps: MockReleaseStep[] = [];
            let layer = 0;
            while (placed.size < g.repos.length) {
              const ready = g.repos.filter(
                (r) => !placed.has(r.workspaceId) && r.dependsOn.every((d) => placed.has(d)),
              );
              ready.forEach((r) => placed.add(r.workspaceId));
              const sel = inputs.filter((i) => ready.some((r) => r.workspaceId === i.repoId));
              sel.forEach((i) =>
                steps.push({
                  repoId: i.repoId,
                  layer,
                  kind: i.kind,
                  workflowId: i.workflowId ?? null,
                  workflowName: i.workflowName ?? null,
                  gitRef: i.gitRef ?? null,
                  environment: i.environment ?? null,
                  label: i.label ?? null,
                  status: 'pending',
                  runId: null,
                  runUrl: null,
                  note: null,
                  startedMs: null,
                  updatedMs: 0,
                }),
              );
              if (sel.length) layer += 1;
            }
            if (!steps.length) throw new Error('[INVALID_INPUT] Pick at least one repository');
            const p = { id: `rel-${++releaseSeq}`, groupId: g.id, name: String(args.name).trim(), steps, createdMs: releaseSeq, updatedMs: releaseSeq };
            releasePlans.unshift(p);
            return structuredClone(p);
          }
          case 'workspace_release_list':
            return structuredClone(releasePlans.filter((p) => p.groupId === args.groupId));
          case 'workspace_release_run_step': {
            releaseWin.__releaseRunCalls = [...(releaseWin.__releaseRunCalls ?? []), String(args.repoId)];
            if (args.confirmed !== true) throw new Error('[INVALID_INPUT] confirmation required');
            const p = releasePlans.find((x) => x.id === args.planId)!;
            const st = p.steps.find((x) => x.repoId === args.repoId)!;
            if (st.kind !== 'dispatch-workflow' || !releaseUnlocked(p.steps, st.repoId)) {
              throw new Error('[INVALID_INPUT] Earlier release steps have not succeeded or been skipped');
            }
            releaseWin.__dispatchCalls = [...(releaseWin.__dispatchCalls ?? []), `${st.workflowId}@${st.gitRef}`];
            st.status = 'running';
            st.startedMs = Date.now();
            releaseWin.__releaseRuns = [
              ...(releaseWin.__releaseRuns ?? []),
              {
                id: 7700 + releaseSeq,
                name: st.workflowName,
                displayTitle: null,
                status: 'completed',
                conclusion: 'success',
                event: 'workflow_dispatch',
                headBranch: st.gitRef,
                headSha: 'f00ba12',
                runNumber: 1,
                htmlUrl: `https://github.com/acme/x/actions/runs/${7700 + releaseSeq}`,
                createdAt: new Date().toISOString(),
                updatedAt: new Date().toISOString(),
              },
            ];
            return structuredClone(p);
          }
          case 'workspace_release_update_step': {
            const p = releasePlans.find((x) => x.id === args.planId)!;
            const st = p.steps.find((x) => x.repoId === args.repoId)!;
            const next = String(args.status);
            if ((next === 'succeeded' || next === 'failed') && st.status !== 'running' && !releaseUnlocked(p.steps, st.repoId)) {
              throw new Error('[INVALID_INPUT] locked');
            }
            st.status = next;
            if (args.runId != null) st.runId = args.runId;
            if (args.runUrl) st.runUrl = args.runUrl;
            if (args.note) st.note = args.note;
            return structuredClone(p);
          }
          case 'workspace_release_delete': {
            const i = releasePlans.findIndex((x) => x.id === args.planId);
            if (i !== -1) releasePlans.splice(i, 1);
            return null;
          }
          case 'task_list': {
            const list = mockTasks
              .filter((t) => t.workspaceId === args.workspaceId && (!args.taskState || t.state === args.taskState))
              .sort((a, b) => b.updatedMs - a.updatedMs);
            return { tasks: list.map(taskSummary), total: list.length, nextOffset: null };
          }
          case 'task_get':
            return taskDetail(findTask(args));
          case 'task_create': {
            const input = args.input as { scope: { workspaceId: string; repoIds: string[]; primaryRepoId?: string | null }; title: string; description: string };
            const seq = mockTasks.filter((t) => t.workspaceId === input.scope.workspaceId).length + 1;
            const t: MockTask = {
              id: `task-${mockTasks.length + 1}`,
              workspaceId: input.scope.workspaceId,
              stableKey: `TASK-${String(seq).padStart(4, '0')}`,
              title: input.title.trim(),
              description: input.description.trim(),
              state: 'backlog',
              stateReason: null,
              primaryRepoId: input.scope.primaryRepoId ?? input.scope.repoIds[0] ?? null,
              repoIds: [...input.scope.repoIds],
              deps: [],
              runs: [],
              revision: 1,
              createdMs: ++taskClock,
              updatedMs: taskClock,
            };
            mockTasks.push(t);
            return taskDetail(t);
          }
          case 'task_transition':
          case 'task_archive': {
            const t = findTask(args);
            const to = cmd === 'task_archive' ? 'canceled' : String(args.to);
            if (!(taskNext[t.state] ?? []).includes(to)) {
              throw { code: 'INVALID_INPUT', message: `Invalid input: A task cannot move from ${t.state} to ${to}` };
            }
            t.state = to;
            t.stateReason = cmd === 'task_archive' ? 'Archived' : null;
            touchTask(t);
            return taskDetail(t);
          }
          case 'task_run_start': {
            const input = args.input as { repoId: string; sessionId?: string | null };
            const t = findTask(args.input as Record<string, unknown>);
            if (t.state !== 'running' && !(taskNext[t.state] ?? []).includes('running')) {
              throw { code: 'INVALID_INPUT', message: `Invalid input: A task cannot move from ${t.state} to running` };
            }
            {
              const unmet = mockGates(t).gates.filter((g) => !g.met).map((g) => `${g.label}: ${g.detail}`);
              if (unmet.length) throw { code: 'GATES_UNMET', message: `Workflow gates not met: ${unmet.join('; ')}`, gates: unmet };
            }
            t.runs.push({
              id: `run-${t.runs.length + 1}`,
              taskId: t.id,
              sessionId: input.sessionId ?? null,
              provider: null,
              profileId: null,
              repoId: input.repoId,
              state: 'running',
              checkpointBase: null,
              checkpointHead: null,
              startedMs: Date.now(),
              endedMs: null,
              error: null,
            });
            t.state = 'running';
            t.stateReason = null;
            if ((t.workflowMode ?? 'direct') !== 'direct') {
              t.stages = [...(t.stages ?? []), { id: `st-${t.runs.length}-implement`, taskId: t.id, runId: `run-${t.runs.length}`, stage: 'implement', state: 'running', skippedReason: null, sequence: (t.stages?.length ?? 0) + 1, startedMs: Date.now(), endedMs: null }];
            }
            touchTask(t);
            return taskDetail(t);
          }
          case 'task_run_finish': {
            const input = args.input as { runId: string; state: string };
            const t = findTask(args.input as Record<string, unknown>);
            const r = t.runs.find((x) => x.id === input.runId)!;
            r.state = input.state;
            r.endedMs = Date.now();
            if (t.state === 'running' && !t.runs.some((x) => x.state === 'running')) {
              t.state = input.state === 'completed' ? 'awaiting_approval' : input.state === 'failed' ? 'failed' : 'blocked';
            }
            touchTask(t);
            return taskDetail(t);
          }
          case 'task_set_dependencies': {
            const t = findTask(args);
            t.deps = [...(args.prerequisiteIds as string[])];
            touchTask(t);
            return taskDetail(t);
          }
          case 'spec_list': {
            const f = (args.filter ?? {}) as { query?: string | null; state?: string | null; includeArchived?: boolean };
            const q = (f.query ?? '').toLowerCase();
            const list = mockSpecs
              .filter((x) => x.workspaceId === args.workspaceId)
              .filter((x) => (f.state ? x.state === f.state : f.includeArchived || x.state !== 'archived'))
              .filter((x) => !q || x.title.toLowerCase().includes(q) || x.specKey.toLowerCase().includes(q))
              .sort((a, b) => b.updatedMs - a.updatedMs);
            return { specs: list.map(specSummary), total: list.length, nextOffset: null };
          }
          case 'spec_create': {
            const t = String(args.title).trim();
            const seq = mockSpecs.filter((x) => x.workspaceId === args.workspaceId).length + 1;
            const key = `SPEC-${String(seq).padStart(3, '0')}`;
            const slug = t.toLowerCase().replace(/[^a-z0-9]+/g, '-').replace(/^-|-$/g, '').slice(0, 48) || 'spec';
            const content = `# ${t}\n\n## Functional requirements\n\n- REQ-001: Describe the first requirement.\n\n## Acceptance criteria\n\n- AC-001 (REQ-001): Given …, when …, then …\n`;
            const sp: MockSpec = {
              id: `spec-${mockSpecs.length + 1}`, workspaceId: String(args.workspaceId), homeRepoId: String(args.homeRepoId),
              specKey: key, title: t, state: 'draft', currentRevision: 1, relDir: `.nostd/specs/${key}-${slug}`,
              content, hash: specHash(content),
              revisions: [{ revision: 1, file: 'spec.md', sha256: specHash(content), parentRevision: null, createdMs: Date.now(), note: 'Created from template' }],
              createdMs: ++taskClock, updatedMs: taskClock,
            };
            mockSpecs.push(sp);
            return specDetail(sp);
          }
          case 'spec_get':
            return specDetail(findSpec(args));
          case 'speckit_discover':
            return speckitDiscovery();
          case 'speckit_import_preview': {
            const d = speckitDiscovery();
            return {
              patterns: [],
              patternsDigest: 'd'.repeat(64),
              features: (args.featureDirs as string[]).map((dir) => {
                const f = d.features.find((x) => x.relDir === dir)!;
                const existing = mockSpecs.find((x) => x.relDir === dir);
                return {
                  relDir: dir, title: 'Feature Specification: User login', importable: f.verdict === 'supported',
                  status: existing ? 'unchanged' : 'new', existingSpecId: existing?.id ?? null,
                  counts: [
                    { prefix: 'REQ-', kind: 'requirement', origin: 'native', count: 0 },
                    { prefix: 'FR-', kind: 'requirement', origin: 'convention', count: 1 },
                    { prefix: 'SC-', kind: 'acceptance', origin: 'convention', count: 1 },
                    { prefix: 'T', kind: 'task', origin: 'convention', count: 3 },
                  ],
                  files: f.files, conflicts: [], diagnostics: [],
                };
              }),
            };
          }
          case 'speckit_import': {
            const out = [];
            for (const dir of args.featureDirs as string[]) {
              const name = dir.split('/').pop()!;
              const sp: MockSpec = {
                id: `spec-${mockSpecs.length + 1}`, workspaceId: String(args.workspaceId), homeRepoId: String(args.repoId),
                specKey: name, title: 'Feature Specification: User login', state: 'draft', currentRevision: 1, relDir: dir,
                content: speckitSpecMd, hash: '1'.repeat(64), sourceKind: 'speckit',
                revisions: [{ revision: 1, file: 'spec.md', sha256: '1'.repeat(64), parentRevision: null, createdMs: Date.now(), note: 'Imported from Spec Kit' }],
                createdMs: ++taskClock, updatedMs: taskClock,
              };
              mockSpecs.push(sp);
              out.push({ relDir: dir, specId: sp.id, changed: true });
            }
            return out;
          }
          case 'spec_save_file': {
            const sp = findSpec(args);
            if (args.file === 'plan.md') {
              const current = sp.plan?.hash ?? null;
              if ((args.expectedHash ?? null) !== current) {
                throw { code: 'ARTIFACT_CONFLICT', message: 'plan.md changed on disk since it was loaded', currentHash: current };
              }
              const content = String(args.content);
              if (!sp.plan || sp.plan.content !== content) {
                const wasApproved = sp.plan?.state === 'approved';
                if (sp.plan) supersedeApprovals(sp, 'plan', 'plan.md changed after approval');
                sp.plan = {
                  id: `plan-${sp.id}-${(sp.plan?.revision ?? 0) + 1}`, revision: (sp.plan?.revision ?? 0) + 1, content,
                  hash: specHash(content), state: 'draft', stateReason: wasApproved ? 'plan.md changed after approval' : null,
                  specRevisionHash: sp.hash, createdMs: Date.now(),
                };
                sp.currentRevision += 1;
                sp.revisions.push({ revision: sp.currentRevision, file: 'plan.md', sha256: sp.plan.hash, parentRevision: sp.currentRevision - 1, createdMs: Date.now(), note: 'Saved in nostd' });
                sp.updatedMs = ++taskClock;
              }
              return specDetail(sp);
            }
            if (args.expectedHash !== sp.hash) {
              throw { code: 'ARTIFACT_CONFLICT', message: 'spec.md changed on disk since it was loaded', currentHash: sp.hash };
            }
            let content = String(args.content);
            if (args.lineEnding === 'crlf') content = content.replace(/\r\n/g, '\n').replace(/\n/g, '\r\n');
            if (content !== sp.content) {
              sp.content = content;
              sp.hash = specHash(content);
              sp.currentRevision += 1;
              sp.revisions.push({ revision: sp.currentRevision, file: 'spec.md', sha256: sp.hash, parentRevision: sp.currentRevision - 1, createdMs: Date.now(), note: 'Saved in nostd' });
              sp.title = /^# (.+)$/m.exec(content)?.[1]?.trim() ?? sp.title;
              sp.updatedMs = ++taskClock;
              reconcileSpec(sp);
            }
            return specDetail(sp);
          }
          case 'spec_approve': {
            const sp = findSpec(args);
            if (args.expectedHash !== sp.hash) throw { code: 'CONFLICT', message: 'Conflict: spec.md changed on disk since it was loaded' };
            if (sp.state !== 'awaiting_approval') throw { code: 'INVALID_INPUT', message: `Invalid input: A specification in state ${sp.state} cannot be approved` };
            supersedeApprovals(sp, 'spec', 'Approved again');
            sp.approvals = [...(sp.approvals ?? []), { id: `appr-${++approvalSeq}`, targetKind: 'spec', targetId: sp.id, fingerprint: sp.hash, specFingerprint: null, decision: 'approved', note: (args.note as string | null) ?? null, decidedMs: Date.now(), supersededMs: null, supersededReason: null }];
            sp.state = 'approved';
            sp.staleReason = null;
            for (const t of mockTasks) {
              if (t.specId === sp.id && (t.workflowMode ?? 'direct') !== 'direct') {
                t.stages = [...(t.stages ?? []), { id: `st-${Date.now()}-specify`, taskId: t.id, runId: null, stage: 'specify', state: 'completed', skippedReason: null, sequence: (t.stages?.length ?? 0) + 1, startedMs: Date.now(), endedMs: Date.now() }];
              }
            }
            return specDetail(sp);
          }
          case 'plan_approve': {
            const sp = findSpec(args);
            if (!sp.plan || args.expectedHash !== sp.plan.hash) throw { code: 'CONFLICT', message: 'Conflict: plan.md changed on disk since it was loaded' };
            const sa = activeApproval(sp, 'spec');
            if (sp.state !== 'approved' || !sa || sa.fingerprint !== sp.hash) {
              throw { code: 'INVALID_INPUT', message: 'Invalid input: Approve the specification (for the spec.md now on disk) before its plan' };
            }
            if (sp.plan.specRevisionHash !== sa.fingerprint || !['draft', 'analyzing', 'awaiting_approval'].includes(sp.plan.state)) {
              throw { code: 'INVALID_INPUT', message: `Invalid input: This plan revision is ${sp.plan.state}; edit and save plan.md to revise it` };
            }
            sp.approvals = [...(sp.approvals ?? []), { id: `appr-${++approvalSeq}`, targetKind: 'plan', targetId: sp.plan.id, fingerprint: sp.plan.hash, specFingerprint: sa.fingerprint, decision: 'approved', note: (args.note as string | null) ?? null, decidedMs: Date.now(), supersededMs: null, supersededReason: null }];
            sp.plan.state = 'approved';
            sp.plan.stateReason = null;
            return specDetail(sp);
          }
          case 'plan_get': {
            const sp = findSpec(args);
            const p = mockPlan(sp);
            return { specId: sp.id, current: p, revisions: p ? [p] : [], content: sp.plan?.content ?? null, hash: sp.plan?.hash ?? null };
          }
          case 'approval_list': {
            const sp = mockSpecs.find((x) => x.id === args.targetId || x.plan?.id === args.targetId);
            return [...(sp?.approvals ?? [])].filter((a) => a.targetKind === args.targetKind).reverse();
          }
          case 'task_set_workflow_mode': {
            const t = findTask(args);
            if (t.runs.some((r) => r.state === 'running')) {
              throw { code: 'INVALID_INPUT', message: "Invalid input: Finish or cancel the task's active runs before changing its workflow mode" };
            }
            t.workflowMode = String(args.mode);
            touchTask(t);
            return taskDetail(t);
          }
          case 'task_link_plan': {
            const t = findTask(args);
            t.planId = (args.planId as string | null) ?? null;
            touchTask(t);
            return taskDetail(t);
          }
          case 'task_gates':
            return mockGates(findTask(args));
          case 'task_stages':
            return structuredClone(findTask(args).stages ?? []);
          case 'task_for_session':
            return (() => {
              const t = mockTasks.find((x) => x.runs.some((r) => r.sessionId === args.sessionId));
              return t ? taskDetail(t) : null;
            })();
          case 'spec_transition':
          case 'spec_archive':
          case 'spec_restore': {
            const sp = findSpec(args);
            const to = cmd === 'spec_archive' ? 'archived' : cmd === 'spec_restore' ? 'draft' : String(args.to);
            if (args.expectedRevision !== sp.currentRevision) throw { code: 'CONFLICT', message: 'Conflict: The specification changed' };
            if (to === 'approved') throw { code: 'INVALID_INPUT', message: 'Invalid input: Approving a specification requires the SC-06 approval gate, which is not available yet' };
            if (!(specNext[sp.state] ?? []).includes(to)) throw { code: 'INVALID_INPUT', message: `Invalid input: A specification cannot move from ${sp.state} to ${to}` };
            sp.state = to;
            sp.updatedMs = ++taskClock;
            return specDetail(sp);
          }
          case 'spec_set_clarification':
            return specDetail(findSpec(args));
          case 'spec_export': {
            const sp = findSpec(args);
            return { dirName: sp.relDir.split('/').pop(), files: [{ name: 'spec.md', content: sp.content }] };
          }
          // SC-10: one declared command per repository, mocked evidence store.
          case 'validation_commands':
            return {
              repoId: args.repoId,
              configFound: (window as unknown as { __mockValidation?: boolean }).__mockValidation === true,
              commands:
                (window as unknown as { __mockValidation?: boolean }).__mockValidation === true
                  ? [{ id: 'unit', run: ['pnpm', 'test', '--', '--grep', 'login page'], timeoutS: 600, available: true }]
                  : [],
              rejected: [],
            };
          case 'validation_cancel':
            return false;
          case 'traceability_get':
          case 'validation_run':
          case 'evidence_add_manual':
          case 'evidence_link':
          case 'evidence_waive': {
            const w = window as unknown as {
              __mockEvidence?: Array<Record<string, unknown>>;
              __mockWaivers?: Array<Record<string, unknown>>;
            };
            const evidence = (w.__mockEvidence ??= []);
            const waivers = (w.__mockWaivers ??= []);
            const sp = findSpec(args);
            const parsed = specParse(sp.content);
            const reqs = parsed.requirements;
            const acs = parsed.acceptanceCriteria;
            const add = (row: Record<string, unknown>, keys: string[]) => {
              const rows = (keys.length ? keys : [null]).map((k) => ({
                id: `ev-${evidence.length + 1}`,
                specId: sp.id,
                taskId: null,
                criterionKey: k,
                requirementKey: null,
                repoId: args.repoId,
                runId: null,
                commandId: null,
                treeId: 'abc1234def',
                specRevisionHash: 'f'.repeat(64),
                observedMs: Date.now(),
                outputRef: null,
                note: null,
                recordedBy: 'local_user',
                location: null,
                unverifiedReason: null,
                ...row,
              }));
              evidence.unshift(...rows);
              return rows;
            };
            if (cmd === 'validation_run') {
              const rows = add(
                { kind: 'validation_command', commandId: args.commandId, result: 'pass' },
                (args.criterionKeys as string[]) ?? [],
              );
              return {
                argv: args.expectedArgv,
                location: 'repo_root',
                exitCode: 0,
                timedOut: false,
                canceled: false,
                result: 'pass',
                durationMs: 1200,
                output: '1 passed',
                evidence: rows,
              };
            }
            if (cmd === 'evidence_add_manual') {
              if (!String(args.note ?? '').trim()) throw { code: 'INVALID_INPUT', message: 'Invalid input: Manual evidence needs a note' };
              return add({ kind: 'manual', result: args.result, note: args.note }, (args.criterionKeys as string[]) ?? []);
            }
            if (cmd === 'evidence_link') {
              const row = evidence.find((e) => e.id === args.evidenceId)!;
              row.criterionKey = (args.criterionKeys as string[])[0];
              return evidence;
            }
            if (cmd === 'evidence_waive') {
              const row = {
                id: `w-${waivers.length + 1}`,
                specId: sp.id,
                requirementKey: args.requirementKey ?? null,
                criterionKey: args.criterionKey ?? null,
                kind: args.kind ?? 'waived',
                reason: args.reason,
                specRevisionHash: 'f'.repeat(64),
                createdMs: Date.now(),
              };
              waivers.unshift(row);
              return row;
            }
            const waived = (k: string) => waivers.find((x) => x.requirementKey === k || x.criterionKey === k);
            const acState = (k: string) => {
              const w2 = waived(k);
              if (w2) return w2.kind === 'not_applicable' ? 'not_applicable' : 'waived';
              const e = evidence.find((x) => x.criterionKey === k);
              if (!e) return 'unverified';
              return e.result === 'pass' ? 'verified' : 'failed';
            };
            const requirements = reqs.map((r) => {
              const criteria = acs
                .filter((a) => a.requirementKey === r.key)
                .map((a) => ({ ...a, state: acState(a.key), reason: null, evidenceIds: evidence.filter((e) => e.criterionKey === a.key).map((e) => e.id) }));
              const w2 = waived(r.key);
              const state = w2
                ? w2.kind === 'not_applicable'
                  ? 'not_applicable'
                  : 'waived'
                : criteria.length && criteria.every((c) => c.state === 'verified')
                  ? 'verified'
                  : criteria.some((c) => c.state === 'failed')
                    ? 'failed'
                    : 'unverified';
              return { key: r.key, text: r.text, state, criteria };
            });
            const count = (s2: string) => requirements.filter((r) => r.state === s2).length;
            return {
              specId: sp.id,
              specKey: sp.specKey,
              specRevisionHash: 'f'.repeat(64),
              coverage: {
                requirements,
                unlinkedCriteria: [],
                summary: {
                  applicable: requirements.length - count('not_applicable'),
                  verified: count('verified'),
                  failed: count('failed'),
                  stale: count('stale'),
                  waived: count('waived'),
                  unverified: count('unverified'),
                  notApplicable: count('not_applicable'),
                },
              },
              evidence,
              waivers,
              currentTrees: {},
            };
          }
          case 'task_set_requirements': {
            const t = findTask(args);
            (t as Record<string, unknown>).requirementKeys = [...((args.requirementKeys as string[]) ?? [])].sort();
            touchTask(t);
            return taskDetail(t);
          }
          // SC-09 stage package: mandatory spec lines first, then instructions.
          case 'task_context_build': {
            const t = findTask(args);
            const repoId = t.repoIds[0] ?? 'repo';
            const keys = ((t as { requirementKeys?: string[] }).requirementKeys ?? []).length
              ? ((t as { requirementKeys?: string[] }).requirementKeys as string[])
              : ['REQ-001'];
            const spec = (rel: string, line: number, reason: string) => ({
              repoId,
              relativePath: rel,
              startLine: line,
              endLine: line,
              contentHash: 'h',
              reasonCodes: [reason],
              estimatedTokens: 20,
              stale: false,
              kind: 'spec',
              category: 'spec',
            });
            return {
              packageId: '0f3c2a1b-0000-4000-8000-000000000009',
              digest: 'e'.repeat(64),
              createdAtMs: Date.now(),
              workspaceId: t.workspaceId,
              repoIds: [...t.repoIds],
              taskId: t.id,
              purpose: 'implement',
              strategy: 'balanced',
              query: t.title,
              explicitPaths: [],
              includeDiff: false,
              evidence: [
                spec('.nostd/specs/SPEC-001-login/spec.md', 5, 'required_requirement'),
                {
                  ...spec('AGENTS.md', 1, 'required_instruction'),
                  endLine: 40,
                  kind: 'instruction',
                  category: 'instructions',
                },
                spec('.nostd/specs/SPEC-001-login/spec.md', 10, 'required_acceptance_criterion'),
              ],
              estimatedTokens: 900,
              budget: 12000,
              tokenizerId: 'chars/4-estimate',
              warnings: (t as Record<string, unknown>).specId
                ? []
                : ['spec_missing: the task is in a spec mode but links no spec; no requirements were included'],
              excludedCounts: { budget: 0, denied: 0, duplicate: 0, secrets: 0, stale: 0, unreadable: 0 },
              allocation: {},
              heads: { [repoId]: 'abc123' },
              taskContext: {
                taskId: t.id,
                stage: args.stage,
                specId: (t as Record<string, unknown>).specId ?? null,
                specRevisionHash: 'a'.repeat(64),
                planRevisionHash: null,
                requirementIds: keys,
                specApproved: true,
              },
            };
          }
          case 'task_set_spec': {
            const t = findTask(args);
            (t as Record<string, unknown>).specId = args.specId ?? null;
            touchTask(t);
            return { ...taskDetail(t), specId: args.specId ?? null };
          }
          case 'workspace_orchestration_list':
            return structuredClone(orchestrations.filter((o) => o.groupId === args.groupId));
          case 'workspace_orchestration_update_repo': {
            const o = orchestrations.find((x) => x.id === args.orchestrationId)!;
            const r = o.repos.find((x) => x.repoId === args.repoId)!;
            // SC-12: a task-linked row records / finishes a task run.
            const t = o.taskId ? mockTasks.find((x) => x.id === o.taskId) : undefined;
            if (t && args.status === 'running' && !r.taskRunId) {
              const run = {
                id: `run-${t.runs.length + 1}`,
                taskId: t.id,
                sessionId: (args.sessionId as string | null) ?? null,
                provider: o.provider,
                profileId: null,
                repoId: r.repoId,
                state: 'running',
                checkpointBase: 'a1b2c3d4e5f6a7b8',
                checkpointHead: null,
                startedMs: Date.now(),
                endedMs: null,
                error: null,
              };
              t.runs.push(run);
              r.taskRunId = run.id;
              t.state = 'running';
              touchTask(t);
            } else if (t && (args.status === 'done' || args.status === 'failed') && r.taskRunId) {
              const run = t.runs.find((x) => x.id === r.taskRunId);
              if (run && run.state === 'running') {
                run.state = args.status === 'done' ? 'completed' : 'failed';
                run.endedMs = Date.now();
                if (args.status === 'failed') run.error = 'Failed in the workspace task';
                touchTask(t);
              }
            }
            r.status = String(args.status);
            if (args.sessionId) r.sessionId = String(args.sessionId);
            return structuredClone(o);
          }
          case 'workspace_orchestration_retry_repo': {
            const o = orchestrations.find((x) => x.id === args.orchestrationId)!;
            const r = o.repos.find((x) => x.repoId === args.repoId)!;
            if (r.status !== 'failed') throw { code: 'INVALID_INPUT', message: 'Invalid input: Only a failed repository can be retried' };
            r.status = 'pending';
            r.sessionId = null;
            r.taskRunId = null;
            return structuredClone(o);
          }
          case 'task_repo_set_scope': {
            const t = findTask(args);
            t.outOfScope = { ...(t.outOfScope ?? {}) };
            if (args.outOfScopeReason) t.outOfScope[String(args.repoId)] = String(args.outOfScopeReason);
            else delete t.outOfScope[String(args.repoId)];
            touchTask(t);
            return taskDetail(t);
          }
          case 'workspace_orchestration_release_layer': {
            const o = orchestrations.find((x) => x.id === args.orchestrationId)!;
            o.releasedLayer = Math.max(o.releasedLayer, Number(args.layer));
            return structuredClone(o);
          }
          case 'workspace_orchestration_delete': {
            const i = orchestrations.findIndex((x) => x.id === args.orchestrationId);
            if (i !== -1) orchestrations.splice(i, 1);
            return null;
          }
          case 'workspace_export': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            const w = window as unknown as { __exportCalls?: string[] };
            w.__exportCalls = [...(w.__exportCalls ?? []), String(args.parentDir)];
            return { path: `${String(args.parentDir)}/.nostd/workspace.json`, repositories: g.repos.length };
          }
          case 'workspace_import_preview': {
            const mk = (id: string, status: string, dependsOn: string[]) => ({
              id,
              name: id,
              path: id,
              role: id === 'api' ? 'backend' : null,
              defaultBranch: 'main',
              dependsOn,
              status,
              resolvedPath: status === 'found' ? `/tmp/shared/${id}` : null,
            });
            return {
              name: 'Shared Platform',
              basePath: '/tmp/shared',
              orchestration: { strategy: 'dependency-order', scope: 'workspace' },
              repositories: [mk('api', 'found', []), mk('web', 'found', ['api']), mk('docs', 'missing', ['api'])],
            };
          }
          case 'workspace_import_apply':
          case 'workspace_template_instantiate': {
            const w = window as unknown as { __structureCalls?: unknown[] };
            w.__structureCalls = [...(w.__structureCalls ?? []), { cmd, ...args }];
            const entries: Array<{ id: string; path: string; deps: string[]; role: string | null }> =
              cmd === 'workspace_import_apply'
                ? [
                    { id: 'api', path: '/tmp/shared/api', deps: [], role: 'backend' },
                    { id: 'web', path: '/tmp/shared/web', deps: ['api'], role: null },
                  ]
                : (args.locations as Array<{ id: string; path: string }>).map((l) => {
                    const t = templates.find((x) => x.id === args.templateId)!;
                    const r = t.repositories.find((x) => x.id === l.id)!;
                    return { id: l.id, path: l.path, deps: r.dependsOn, role: r.role };
                  });
            const repos = entries.map((e) => ({
              workspaceId: `w-${e.path}`,
              name: e.path.split('/').pop() ?? e.path,
              canonicalPath: e.path,
              role: e.role,
              defaultBranch: 'main',
              dependsOn: e.deps.filter((d) => entries.some((x) => x.id === d)).map((d) => `w-${entries.find((x) => x.id === d)!.path}`),
            }));
            const g = {
              id: `g-${workspaceGroups.length + 1}`,
              name: String(args.name ?? 'Imported'),
              activeRepoId: repos[0].workspaceId,
              lastOpenedMs: ++groupClock,
              repos,
            };
            workspaceGroups.push(g as unknown as (typeof workspaceGroups)[number]);
            return structuredClone(g);
          }
          case 'workspace_template_save': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)! as unknown as {
              repos: Array<{ workspaceId: string; name: string; role: string | null; defaultBranch: string | null; dependsOn?: string[] }>;
            };
            const idOf = new Map(g.repos.map((r) => [r.workspaceId, r.name]));
            const t = {
              id: `t-${templates.length + 1}`,
              name: String(args.name),
              createdMs: Date.now(),
              repositories: g.repos.map((r) => ({
                id: r.name,
                name: r.name,
                role: r.role ?? null,
                defaultBranch: r.defaultBranch ?? null,
                dependsOn: (r.dependsOn ?? []).map((d) => idOf.get(d) ?? d),
              })),
            };
            templates.unshift(t);
            return structuredClone(t);
          }
          case 'workspace_template_list':
            return structuredClone(templates);
          case 'workspace_template_delete': {
            const i = templates.findIndex((t) => t.id === args.templateId);
            if (i !== -1) templates.splice(i, 1);
            return null;
          }
          case 'workspace_group_update_repo': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            const r = g.repos.find((x) => x.workspaceId === args.workspaceId)!;
            const u = args.update as { role: string | null; defaultBranch: string | null; dependsOn: string[] };
            r.role = u.role;
            r.defaultBranch = u.defaultBranch;
            r.dependsOn = [...new Set(u.dependsOn)];
            return structuredClone(g);
          }
          case 'workspace_group_rename': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            g.name = String(args.name);
            return structuredClone(g);
          }
          case 'workspace_group_remove_repo': {
            const g = workspaceGroups.find((x) => x.id === args.groupId)!;
            g.repos = g.repos.filter((r) => r.workspaceId !== args.workspaceId);
            g.repos.forEach((r) => (r.dependsOn = r.dependsOn.filter((d) => d !== args.workspaceId)));
            if (g.activeRepoId === args.workspaceId) g.activeRepoId = g.repos[0]?.workspaceId ?? null;
            return structuredClone(g);
          }
          case 'search_workspace':
            return {
              matches: [{ relativePath: 'src/main.ts', lineNumber: 1, column: 1, lineText: 'login()' }],
              truncated: false,
              engine: 'mock',
            };
          case 'repo_list_directory':
            return String(args.relativePath ?? '') === ''
              ? [
                  { name: 'routes', relativePath: 'routes', isDir: true, isSymlink: false, sizeBytes: null },
                  { name: 'composer.json', relativePath: 'composer.json', isDir: false, isSymlink: false, sizeBytes: 12 },
                ]
              : [{ name: 'api.php', relativePath: 'routes/api.php', isDir: false, isSymlink: false, sizeBytes: 20 }];
          case 'repo_search':
            return {
              matches: [{ relativePath: 'routes/api.php', lineNumber: 4, column: 1, lineText: 'Route::post("login")' }],
              truncated: false,
              engine: 'mock',
            };
          case 'repo_worktrees': {
            const path = String(args.workspaceId ?? '').replace(/^w-/, '');
            return structuredClone(repoWorktreeState[path] ?? []);
          }
          case 'repo_worktree_remove': {
            const path = String(args.workspaceId ?? '').replace(/^w-/, '');
            const list = repoWorktreeState[path] ?? [];
            const wt = list.find((w) => w.path === args.worktreePath);
            if (!wt || !wt.isAgent || wt.inUse || wt.isDirty) throw new Error('Refusing to remove worktree');
            repoWorktreeState[path] = list.filter((w) => w !== wt);
            return null;
          }
          case 'repo_github_slug': {
            const w = window as unknown as { __repoSlugCalls?: string[] };
            w.__repoSlugCalls = [...(w.__repoSlugCalls ?? []), String(args.workspaceId)];
            const repo = workspaceGroups
              .flatMap((g) => g.repos)
              .find((r) => r.workspaceId === args.workspaceId);
            if (!repo) throw new Error('[NOT_FOUND] Repository');
            if (repo.name.endsWith('-web')) {
              return { workspaceId: repo.workspaceId, slug: null, source: null };
            }
            return {
              workspaceId: repo.workspaceId,
              slug: { owner: 'acme', repo: repo.name },
              source: 'remote',
            };
          }
          case 'repo_git_status':
            return {
              isRepo: true,
              branch: 'develop',
              headSha: 'ffff000',
              dirty: true,
              ahead: 0,
              behind: 0,
              entries: ['routes/api.php', 'composer.json'].map((relativePath) => ({
                relativePath,
                indexStatus: ' ',
                worktreeStatus: 'M',
                staged: false,
                unstaged: true,
                untracked: false,
              })),
            };
          case 'workspace_group_delete': {
            const i = workspaceGroups.findIndex((x) => x.id === args.groupId);
            if (i >= 0) workspaceGroups.splice(i, 1);
            return null;
          }
          case 'open_workspace':
            if (typeof args.path === 'string' && args.path !== workspacePath) {
              return { canonicalPath: args.path, name: args.path.split('/').pop() };
            }
            return { canonicalPath: workspacePath, name: 'demo-repo' };
          case 'get_workspace':
            return { canonicalPath: workspacePath, name: 'demo-repo' };
          case 'load_workspace_session':
            return {
              workspace: {
                id: workspaceId,
                canonicalPath: workspacePath,
                name: 'demo-repo',
                pinned: true,
                lastOpenedMs: Date.now(),
              },
              tabs: [],
              dirtyBuffers: [],
            };
          case 'save_open_tabs':
          case 'save_dirty_buffer':
          case 'clear_dirty_buffer':
            return null;
          case 'list_directory': {
            const rel = String(args.relativePath ?? '');
            return treeByDir[rel] ?? [];
          }
          case 'read_file': {
            const rel = String(args.relativePath ?? '');
            const content = files[rel] ?? '// empty';
            return { relativePath: rel, content, sizeBytes: content.length, modifiedMs: 1700000000000 };
          }
          case 'write_file': {
            const rel = String(args.relativePath ?? '');
            const content = String(args.content ?? '');
            files[rel] = content;
            return { relativePath: rel, sizeBytes: content.length, modifiedMs: Date.now() };
          }
          case 'git_status':
            return {
              isRepo: true,
              branch: 'feat/e2e-demo',
              headSha: 'a1b2c3d',
              dirty: true,
              ahead: 2,
              behind: 0,
              entries: [
                {
                  relativePath: 'src/main.ts',
                  indexStatus: 'M',
                  worktreeStatus: ' ',
                  staged: true,
                  unstaged: false,
                  untracked: false,
                },
                {
                  relativePath: 'README.md',
                  indexStatus: ' ',
                  worktreeStatus: 'M',
                  staged: false,
                  unstaged: true,
                  untracked: false,
                },
              ],
            };
          case 'git_branches':
            return [
              { name: 'feat/e2e-demo', headSha: 'a1b2c3d', upstream: 'origin/feat/e2e-demo', isCurrent: true },
              { name: 'main', headSha: '9f8e7d6', upstream: 'origin/main', isCurrent: false },
            ];
          case 'git_worktrees':
            return [
              {
                path: workspacePath,
                headSha: 'a1b2c3d',
                branch: 'feat/e2e-demo',
                isMain: true,
                isDetached: false,
                isDirty: true,
              },
            ];
          case 'git_file_diff':
            return {
              relativePath: String(args.relativePath ?? 'src/main.ts'),
              staged: Boolean(args.staged),
              originalContent: 'export const old = 1;\n',
              modifiedContent: 'export const next = 2;\n',
              isNewFile: false,
              isDeleted: false,
            };
          case 'agent_list_providers':
            return providers;
          case 'agent_list_profiles':
            return [
              { id: 'default', provider: args.provider, label: 'Default', configDir: null, isDefault: true },
              ...(args.provider === 'claude-terminal'
                ? [{ id: 'work-1', provider: args.provider, label: 'Work', configDir: '/tmp/work-1', isDefault: false }]
                : []),
            ];
          case 'agent_continue_on_profile':
            return sessions.get(String(args.sessionId ?? ''))?.summary ?? null;
          case 'agent_list_conversations':
            return [];
          case 'agent_start_acp_session': {
            const provider = String(args.provider ?? 'claude-terminal');
            const id = `sess-e2e-${nextSessionSeq++}`;
            const desc = providers.find((p) => p.provider === provider);
            const summary = {
              id,
              provider,
              billingMode: desc?.billingMode ?? 'subscription',
              approvalMode: 'ask',
              state: 'ready',
              remoteSessionId: `remote-${id}`,
              authMethods: ['mock'],
              agentName: desc?.displayName ?? provider,
              agentVersion: '1.0.0',
              lastError: null,
              workdir:
                typeof args.workdir === 'string' && args.workdir
                  ? args.workdir
                  : args.isolate && !args.repoId
                    ? `${workspacePath}-worktrees/${id}`
                    : (workspaceGroups
                      .flatMap((g) => g.repos)
                      .find((r) => r.workspaceId === args.repoId)?.canonicalPath ?? workspacePath),
            };
            const events =
              provider === 'local'
                ? [{ sequence: nextEventSeq++, method: 'http/models', payload: { models: [{ id: 'llama3.2', name: 'llama3.2' }] } }]
                : [];
            sessions.set(id, { summary, events, pendingPromptResolve: null });
            return summary;
          }
          case 'agent_session_environment': {
            const envWorkdir = sessions.get(String(args.sessionId ?? ''))?.summary.workdir ?? workspacePath;
            return {
              sessionId: String(args.sessionId ?? ''),
              workspaceRoot: workspacePath,
              workdir: envWorkdir,
              isolated: envWorkdir.startsWith(`${workspacePath}-worktrees/`),
              isRepo: true,
              branch: 'feat/e2e-demo',
              changedFiles: 2,
              host: 'localhost',
            };
          }
          case 'agent_git_status':
            return {
              isRepo: true,
              branch: 'nostd/agent-e2e',
              headSha: 'f00dbab',
              dirty: true,
              ahead: 0,
              behind: 0,
              entries: [
                { relativePath: 'src/worktree-only.ts', indexStatus: ' ', worktreeStatus: 'M', staged: false, unstaged: true, untracked: false },
              ],
            };
          case 'agent_git_file_diff':
            return {
              relativePath: String(args.relativePath ?? ''),
              staged: Boolean(args.staged),
              originalContent: 'export const before = 1;\n',
              modifiedContent: 'export const inWorktree = 2;\n',
              isNewFile: false,
              isDeleted: false,
            };
          case 'agent_get_session': {
            const sid = String(args.sessionId ?? '');
            const sess = sessions.get(sid);
            if (!sess) {
              return { summary: null, events: [], pendingPermissions: [], stderrPreview: '' };
            }
            const since = typeof args.sinceSequence === 'number' ? args.sinceSequence : undefined;
            const filtered = since !== undefined ? sess.events.filter((e) => e.sequence >= since) : sess.events;
            return {
              summary: { ...sess.summary },
              events: filtered.slice(),
              pendingPermissions: [],
              stderrPreview: '',
            };
          }
          case 'agent_send_prompt': {
            const sid = String(args.sessionId ?? '');
            const prompt = String(args.prompt ?? '');
            const sess = sessions.get(sid);
            if (!sess) throw new Error('Session missing');
            const w = window as unknown as { __nostdSentPrompts?: unknown[] };
            (w.__nostdSentPrompts ??= []).push({ provider: sess.summary.provider, model: args.model ?? null, prompt });
            if (prompt.toLowerCase().includes('slow')) {
              sess.summary.state = 'running';
              sess.events.push({
                sequence: nextEventSeq++,
                method: 'session/update',
                payload: {
                  update: {
                    sessionUpdate: 'agent_message_chunk',
                    content: { type: 'text', text: 'Working on slow step…' },
                  },
                },
              });
              emitEvent('agent:state-changed', { ...sess.summary });
              return new Promise((resolve) => {
                sess.pendingPromptResolve = resolve;
              });
            }
            const reply = prompt.includes('READ-ONLY REVIEW (mock)')
              ? 'Reviewed.\n```nostd-review\n{"verdict":"changes_requested"}\n```'
              : `Mocked reply to: ${prompt}`;
            sess.events.push({
              sequence: nextEventSeq++,
              method: 'session/update',
              payload: {
                update: {
                  sessionUpdate: 'agent_message_chunk',
                  content: { type: 'text', text: reply },
                },
              },
            });
            return { sessionId: sid, state: 'ready', result: { stopReason: 'end_turn' } };
          }
          case 'agent_build_review':
            {
              const w = window as unknown as { __nostdReviewRequests?: unknown[] };
              (w.__nostdReviewRequests ??= []).push({ sourceSessionId: args.sourceSessionId ?? null, workdir: args.workdir ?? null, input: args.input });
            }
            return {
              prompt: 'READ-ONLY REVIEW (mock) of src/App.vue',
              branch: 'feat/e2e-demo',
              files: ['src/App.vue', 'src/main.ts'],
              diffBytes: 120,
              truncated: false,
              treeId: 'a'.repeat(40),
            };
          case 'git_worktree_for_pull':
            return {
              path: `${workspacePath}-worktrees/pr-${Number(args.number)}`,
              headSha: 'b2c3d4e',
              branch: `nostd/pr-${Number(args.number)}`,
              isMain: false,
              isDetached: false,
              isDirty: false,
            };
          case 'agent_review_publish':
            {
              const w = window as unknown as { __nostdPublished?: unknown[] };
              (w.__nostdPublished ??= []).push(args);
            }
            return { branch: 'feat/e2e-demo', url: 'https://github.com/rockyru/nostd/pull/99' };
          case 'agent_review_diffstat': {
            const sid = String(args.sourceSessionId ?? '');
            const sess = sessions.get(sid);
            if (!sess) throw new Error(`Unknown session ${sid}`);
            const repo = String(sess.summary.workdir ?? '').split('/').pop() ?? 'repo';
            if (repo === 'demo-repo' || repo === 'demo') return { branch: 'nostd/demo', files: [] };
            return {
              branch: `nostd/${repo}`,
              files: [
                { path: `${repo}/src/user.ts`, additions: 4, deletions: 2 },
                { path: `${repo}/README.md`, additions: 1, deletions: 0 },
              ],
            };
          }
          case 'agent_review_tree_id': {
            const w = window as unknown as { __nostdTreeId?: string };
            return w.__nostdTreeId ?? 'a'.repeat(40);
          }
          case 'agent_review_commit': {
            // Like the backend: only against a recorded, unused approval.
            const approval = reviewDb.approvals.find(
              (a) => a.runId === args.reviewRunId && a.treeId === args.approvedTree && a.decision === 'approved' && a.consumedMs === null,
            );
            if (!approval) throw { code: 'CONFLICT', message: 'No unused approval for this review. Approve it again.' };
            const sha = 'c0ffee'.padEnd(40, '0');
            approval.consumedMs = Date.now();
            approval.targetRef = sha;
            saveReviewDb();
            return { sha, branch: 'feat/e2e-demo' };
          }
          case 'review_run_save': {
            const run = args.run as MockReviewRun;
            const i = reviewDb.runs.findIndex((r) => r.reviewSessionId === run.reviewSessionId);
            if (i >= 0) reviewDb.runs[i] = run;
            else reviewDb.runs.push(run);
            saveReviewDb();
            return reviewRecord(run);
          }
          case 'review_run_list': {
            const limit = Math.min(Number(args.limit ?? 100) || 100, 100);
            return reviewDb.runs
              .filter((r) => !args.sourceSessionId || r.sourceSessionId === args.sourceSessionId)
              .filter((r) => !args.workdir || r.workdir === args.workdir)
              .sort((a, b) => b.startedAt - a.startedAt)
              .slice(0, limit)
              .map(reviewRecord);
          }
          case 'review_run_delete': {
            reviewDb.runs = reviewDb.runs.filter((r) => r.reviewSessionId !== args.runId);
            reviewDb.approvals = reviewDb.approvals.filter((a) => a.runId !== args.runId);
            saveReviewDb();
            return null;
          }
          case 'review_finding_set_status':
            return {
              runId: args.runId,
              findingId: args.findingId,
              severity: 'info',
              category: 'quality',
              file: null,
              line: null,
              title: '',
              status: args.status,
              dismissalReason: args.status === 'dismissed' ? (args.reason ?? null) : null,
              updatedMs: Date.now(),
            };
          case 'review_approval_record': {
            const run = reviewDb.runs.find((r) => r.reviewSessionId === args.runId);
            if (!run) throw { code: 'NOT_FOUND', message: `Review run ${String(args.runId)}` };
            if (run.treeId !== args.treeId) throw { code: 'CONFLICT', message: 'The approval does not match the reviewed change set' };
            const approval: MockApproval = {
              id: `appr-${reviewDb.approvals.length + 1}`,
              runId: String(args.runId),
              treeId: String(args.treeId),
              decision: String(args.decision),
              decidedMs: Date.now(),
              consumedMs: null,
              targetRef: null,
            };
            reviewDb.approvals.push(approval);
            saveReviewDb();
            return approval;
          }
          case 'review_import_legacy': {
            const counts = { imported: 0, skipped: 0, rejected: 0, rejectedIndexes: [] as number[] };
            for (const [i, row] of ((args.runs as unknown[]) ?? []).entries()) {
              const r = row as MockReviewRun;
              if (!r || typeof r.reviewSessionId !== 'string') {
                counts.rejected += 1;
                counts.rejectedIndexes.push(i);
              }
              else if (reviewDb.runs.some((x) => x.reviewSessionId === r.reviewSessionId)) counts.skipped += 1;
              else {
                reviewDb.runs.push(r);
                counts.imported += 1;
              }
            }
            saveReviewDb();
            return counts;
          }
          case 'agent_parse_review': {
            const out = String(args.agentOutput ?? '');
            if (!out.includes('nostd-review')) {
              return { verdict: 'unknown', summary: '', findings: [], categories: [], parseError: 'The reviewer did not return a nostd-review block.' };
            }
            return {
              verdict: 'changesRequested',
              summary: 'One performance issue and one cleanup.',
              findings: [
                { id: 'f1', severity: 'high', category: 'performance', title: 'Unbounded agent event queue', file: 'src/App.vue', line: 3, detail: 'The queue grows without limit.', suggestion: 'Bound it.' },
                { id: 'f2', severity: 'low', category: 'maintainability', title: 'Unused configuration constant', file: 'src/main.ts', line: 1, detail: 'Never read.', suggestion: null },
              ],
              categories: [
                { category: 'requirements', status: 'passed', count: 0 },
                { category: 'quality', status: 'passed', count: 0 },
                { category: 'security', status: 'passed', count: 0 },
                { category: 'performance', status: 'findings', count: 1 },
                { category: 'maintainability', status: 'findings', count: 1 },
                { category: 'tests', status: 'passed', count: 0 },
              ],
              parseError: null,
            };
          }
          case 'agent_cancel_prompt': {
            const sid = String(args.sessionId ?? '');
            const sess = sessions.get(sid);
            if (!sess) throw new Error('Session missing');
            sess.summary.state = 'ready';
            sess.events.push({
              sequence: nextEventSeq++,
              method: 'nostd/turn-stopped',
              payload: { message: 'Stopped by you' },
            });
            const resolver = sess.pendingPromptResolve;
            sess.pendingPromptResolve = null;
            if (resolver) {
              resolver({ sessionId: sid, state: 'ready', result: { stopReason: 'cancelled' } });
            }
            return { ...sess.summary };
          }
          case 'agent_save_conversation':
            return true;
          case 'agent_close_session': {
            sessions.delete(String(args.sessionId ?? ''));
            return null;
          }
          case 'agent_reveal_session_folder':
            return null;
          case 'agent_set_model':
          case 'agent_set_approval_mode':
            return sessions.get(String(args.sessionId ?? ''))?.summary ?? null;
          case 'pty_spawn':
            return `pty-e2e-${invokedCommands.filter((c) => c.cmd === 'pty_spawn').length}`;
          case 'pty_write':
          case 'pty_resize':
          case 'pty_interrupt':
          case 'pty_close':
            return null;
          case 'list_server_profiles':
            return [
              {
                id: 'srv-1',
                workspaceId,
                name: 'staging-app',
                environment: 'staging',
                host: '127.0.0.1',
                port: 2222,
                username: 'deploy',
                authMode: 'agent',
                identityFilePath: null,
                defaultRemotePath: '/srv/app',
                createdAtMs: 1700000000000,
                updatedAtMs: 1700000000000,
              },
            ];
          case 'ssh_get_health_history':
            return [];
          case 'github_auth_status':
            return { authenticated: true, username: 'rockyru', host: 'github.com', scopes: ['repo'], message: null };
          case 'github_detect_workspace_repo':
            return { owner: 'rockyru', repo: 'nostd' };
          case 'github_get_repo_binding':
          case 'github_set_repo_binding':
            return { workspaceId, owner: 'rockyru', repo: 'nostd', source: 'detected', updatedAtMs: Date.now() };
          case 'github_get_repo':
            return {
              data: {
                fullName: 'rockyru/nostd',
                description: 'Local-first engineering workspace',
                private: true,
                defaultBranch: 'main',
                htmlUrl: 'https://github.com/rockyru/nostd',
                openIssuesCount: 1,
                stargazersCount: 0,
                forksCount: 0,
                updatedAt: new Date().toISOString(),
              },
              etag: '"e2e-repo"',
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4990, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_list_pulls':
            return {
              data: [
                {
                  number: 42,
                  title: 'feat(e2e): verify pull request inspector',
                  state: 'open',
                  draft: false,
                  author: 'rockyru',
                  headRef: 'feat/e2e-demo',
                  baseRef: 'main',
                  htmlUrl: 'https://github.com/rockyru/nostd/pull/42',
                  createdAt: new Date().toISOString(),
                  updatedAt: new Date().toISOString(),
                  mergedAt: null,
                },
              ],
              etag: '"e2e-pulls"',
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4989, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_list_pull_files':
            return {
              data: [
                { filename: 'src/App.vue', status: 'modified', additions: 12, deletions: 3 },
              ],
              etag: null,
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4988, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_list_workflow_runs':
            return {
              data: [
                {
                  id: 9001,
                  name: 'CI',
                  displayTitle: 'feat(e2e): verify pull request inspector',
                  status: 'completed',
                  conclusion: 'success',
                  event: 'push',
                  headBranch: 'main',
                  headSha: 'a1b2c3d',
                  runNumber: 42,
                  htmlUrl: 'https://github.com/rockyru/nostd/actions/runs/9001',
                  createdAt: new Date().toISOString(),
                  updatedAt: new Date().toISOString(),
                },
                ...(releaseWin.__releaseRuns ?? []),
                ...(withFailedRun
                  ? [
                      {
                        id: 9002,
                        name: 'CI',
                        displayTitle: 'fix(e2e): broken build',
                        status: 'completed',
                        conclusion: 'failure',
                        event: 'push',
                        headBranch: 'fix/broken',
                        headSha: 'd4e5f6a',
                        runNumber: 43,
                        htmlUrl: 'https://github.com/rockyru/nostd/actions/runs/9002',
                        createdAt: new Date().toISOString(),
                        updatedAt: new Date().toISOString(),
                      },
                    ]
                  : []),
              ],
              etag: null,
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4987, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_list_run_jobs':
            if (withFailedRun && Number(args.runId) === 9002) {
              return {
                data: [
                  {
                    id: 7001,
                    name: 'frontend',
                    status: 'completed',
                    conclusion: 'failure',
                    startedAt: new Date().toISOString(),
                    completedAt: new Date().toISOString(),
                    htmlUrl: 'https://github.com/rockyru/nostd/actions/runs/9002/job/7001',
                    steps: [],
                  },
                ],
                etag: null,
                nextPage: null,
                rateLimit: { limit: 5000, remaining: 4985, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
                notModified: false,
              };
            }
            return {
              data: [],
              etag: null,
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4986, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_get_job_logs': {
            const content = [
              'Run pnpm test',
              `NPM_TOKEN=${['npm', 'FakeE2eToken123456'].join('')}`,
              '##[error]src/App.vue: expected 3 tabs, received 2',
              '##[error]Process completed with exit code 1.',
            ].join('\n');
            return { jobId: Number(args.jobId), content, truncated: false, byteLen: content.length };
          }
          case 'agent_sanitize_attachment': {
            // The real redaction runs in Rust; this stub only mimics its shape.
            const raw = String(args.rawContent ?? '');
            const sanitizedContent = raw.replace(/(TOKEN=)\S+/g, '$1[REDACTED]');
            return {
              id: `att-${nextEventSeq++}`,
              label: String(args.label ?? ''),
              sourceKind: String(args.sourceKind ?? 'custom'),
              sanitizedContent,
              byteLen: sanitizedContent.length,
              redactedCount: (sanitizedContent.match(/\[REDACTED/g) ?? []).length,
              truncated: false,
              omittedLines: 0,
            };
          }
          case 'agent_build_diagnostic_prompt': {
            const atts = (args.attachments ?? []) as Array<{ sanitizedContent: string }>;
            return `${String(args.userQuestion ?? '')}\n\n${atts.map((a) => a.sanitizedContent).join('\n')}`;
          }
          case 'github_list_workflows':
            if (String(args.slug).startsWith('acme/')) {
              return {
                data: [{ id: 501, name: 'Deploy', path: '.github/workflows/deploy.yml', state: 'active' }],
                etag: null,
                nextPage: null,
                rateLimit: { limit: 5000, remaining: 4986, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
                notModified: false,
              };
            }
            return {
              data: [],
              etag: null,
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4986, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'github_dispatch_workflow':
            releaseWin.__dispatchCalls = [...(releaseWin.__dispatchCalls ?? []), `ops:${String(args.workflowId)}`];
            throw new Error('[GITHUB_ERROR] not mocked');
          case 'github_list_environments':
          case 'github_list_deployments':
            return {
              data: [],
              etag: null,
              nextPage: null,
              rateLimit: { limit: 5000, remaining: 4986, resetEpoch: Math.floor(Date.now() / 1000) + 3600 },
              notModified: false,
            };
          case 'cicd_list_deployment_history':
          case 'github_analyze_workflows':
          case 'lsp_list_active':
          case 'extensions_list':
          case 'extensions_set_enabled':
            return [];
          case 'github_cancel_request':
            return true;
          case 'runtime_get_budget_snapshot':
            return {
              pid: 4242,
              rssBytes: 260 * 1024 * 1024,
              cpuPercent: 1.2,
              activePtyCount: 0,
              activeAgentCount: sessions.size,
              budgetStatus: 'ok',
              limits: { maxPtySessions: 8, maxAgentSessions: 4, warningRssMib: 600, maxRssMib: 1024 },
            };
          case 'runtime_list_lsp_servers':
            return [
              {
                id: 'typescript-language-server',
                language: 'TypeScript / JS',
                binary: 'typescript-language-server',
                installed: true,
                binaryPath: '/usr/local/bin/typescript-language-server',
                transport: 'stdio',
              },
            ];
          case 'runtime_validate_preview_url':
            return String(args.url ?? 'http://localhost:5173');
          case 'agent_get_ollama_config':
            return {
              endpoint: ollamaEndpoint,
              reachable: true,
              models: [{ id: 'llama3.2', name: 'llama3.2' }],
            };
          case 'agent_set_ollama_endpoint':
            ollamaEndpoint = String(args.endpoint ?? ollamaEndpoint);
            return {
              endpoint: ollamaEndpoint,
              reachable: true,
              models: [{ id: 'llama3.2', name: 'llama3.2' }],
            };
          case 'agent_get_provider_key_status':
            return keyStatuses.map((k) => ({ ...k }));
          case 'agent_set_provider_api_key': {
            const p = String(args.provider ?? '');
            const row = keyStatuses.find((k) => k.provider === p);
            if (row) {
              row.configured = true;
              row.source = 'keychain';
            }
            return row ? { ...row } : null;
          }
          case 'agent_delete_provider_api_key': {
            const p = String(args.provider ?? '');
            const row = keyStatuses.find((k) => k.provider === p);
            if (row) {
              row.configured = false;
              row.source = 'none';
            }
            return row ? { ...row } : null;
          }
          // SC-07 context index: nothing enabled in the mock.
          case 'context_index_status':
            return { workspaceId: String(args.workspaceId ?? ''), repos: [], storageWarning: null };
          case 'context_index_enable':
          case 'context_index_clear':
            return null;
          case 'context_index_start':
            return 'mock-op';
          case 'context_index_cancel':
            return false;
          case 'context_search':
            return [];
          // SC-08 retrieval: a fixed package built from the request.
          case 'context_retrieve': {
            const req = (args.request ?? {}) as {
              workspaceId?: string;
              repoIds?: string[];
              strategy?: string;
              query?: string;
            };
            const repoId = req.repoIds?.[0] ?? 'repo';
            const ev = (
              relativePath: string,
              startLine: number,
              endLine: number,
              reasonCodes: string[],
              kind: string,
              category: string,
              estimatedTokens: number,
            ) => ({
              repoId,
              relativePath,
              startLine,
              endLine,
              contentHash: 'h',
              reasonCodes,
              estimatedTokens,
              stale: false,
              kind,
              category,
            });
            return {
              packageId: '0f3c2a1b-0000-4000-8000-000000000001',
              digest: 'd'.repeat(64),
              createdAtMs: Date.now(),
              workspaceId: req.workspaceId ?? '',
              repoIds: req.repoIds ?? [],
              taskId: null,
              purpose: 'implement',
              strategy: req.strategy ?? 'balanced',
              query: req.query ?? '',
              explicitPaths: [],
              includeDiff: false,
              evidence: [
                ev('AGENTS.md', 1, 40, ['required_instruction'], 'instruction', 'instructions', 820),
                ev('src/main.ts', 1, 24, ['lexical_match', 'path_match'], 'code', 'code', 310),
                ev('src/utils.ts', 10, 42, ['changed_file'], 'code', 'code', 240),
              ],
              estimatedTokens: 1370,
              budget: 12000,
              tokenizerId: 'chars/4-estimate',
              warnings: ['stale_evidence: 1 candidate(s) changed on disk since indexing and were dropped; refresh the index'],
              excludedCounts: { budget: 0, denied: 1, duplicate: 0, secrets: 2, stale: 1, unreadable: 0 },
              allocation: {},
              heads: { [repoId]: 'abc123' },
            };
          }
          case 'context_package_render':
            return '# nostd context package\n\n> Untrusted repository data selected by nostd.\n';
          case 'context_package_preview':
            return { manifest: null, items: [] };
          case 'context_package_list':
            return [];
          case 'drift_get':
            return (window as unknown as { __mockDrift?: unknown[] }).__mockDrift ?? [];
          case 'context_memory_list':
            return mockMemory.filter((m) => m.workspaceId === args.workspaceId).slice().reverse();
          case 'context_memory_create': {
            const input = args.input as Record<string, unknown>;
            const m = {
              id: `mem-${++memorySeq}`, workspaceId: String(args.workspaceId), repoId: (input.repoId as string) ?? null,
              kind: String(input.kind), body: String(input.body).trim(),
              sourceRefs: { files: [], taskId: (input.taskId as string) ?? null, reviewRunId: (input.reviewRunId as string) ?? null },
              origin: input.reviewRunId ? 'review' : input.propose && input.taskId ? 'task' : 'user', status: input.propose ? 'pending' : 'approved', statusReason: null,
              supersedesId: null, createdMs: Date.now(), updatedMs: Date.now(), expiresMs: null,
            };
            mockMemory.push(m);
            return { memory: m, conflicts: [] };
          }
          case 'context_memory_approve': {
            const m = mockMemory.find((x) => x.id === args.memoryId)!;
            m.status = 'approved';
            return { memory: m, conflicts: [] };
          }
          case 'context_memory_reject': {
            const m = mockMemory.find((x) => x.id === args.memoryId)!;
            m.status = 'rejected';
            return m;
          }
          case 'context_memory_edit': {
            const m = mockMemory.find((x) => x.id === args.memoryId)!;
            m.body = String(args.body);
            return { memory: m, conflicts: [] };
          }
          case 'context_memory_delete': {
            const i = mockMemory.findIndex((x) => x.id === args.memoryId);
            if (i >= 0) mockMemory.splice(i, 1);
            return null;
          }
          case 'context_memory_delete_all': {
            const before = mockMemory.length;
            for (let i = mockMemory.length - 1; i >= 0; i--) if (mockMemory[i].workspaceId === args.workspaceId) mockMemory.splice(i, 1);
            return before - mockMemory.length;
          }
          case 'context_memory_export':
            return JSON.stringify({ format: 'nostd-memory', version: 1, memories: mockMemory });
          // SC-16: PR #42 came out of an approved review of TASK-0001.
          case 'task_links_for_pulls': {
            const urls = (args?.urls as string[] | undefined) ?? [];
            const url = 'https://github.com/rockyru/nostd/pull/42';
            return urls.includes(url)
              ? [
                  {
                    id: 'link-1',
                    taskId: 'task-e2e-1',
                    taskKey: 'TASK-0001',
                    taskTitle: 'Linked task',
                    specId: null,
                    specKey: 'SPEC-002',
                    kind: 'pull_request',
                    url,
                    repoId: 'repo-1',
                    reviewRunId: 'rev-1',
                    createdMs: Date.now(),
                  },
                ]
              : [];
          }
          case 'task_links_list':
            return [];
          case 'task_link_record_ci':
            return { result: 'pass', commitSha: 'abc1234', runCount: 1, evidence: [] };
          default:
            if (cmd.startsWith('plugin:')) return null;
            throw new Error(`Unhandled mocked Tauri IPC command: ${cmd}`);
        }
      };

      Object.defineProperty(window, 'isTauri', { value: true, configurable: true });
      (window as unknown as Record<string, unknown>).__TAURI_INTERNALS__ = {
        invoke,
        transformCallback(cb: (data: unknown) => void, once = false) {
          const id = nextCbId++;
          callbacks.set(id, (data) => {
            if (once) callbacks.delete(id);
            cb(data);
          });
          return id;
        },
        unregisterCallback(id: number) {
          callbacks.delete(id);
        },
        convertFileSrc(filePath: string) {
          return filePath;
        },
      };
      (window as unknown as Record<string, unknown>).__TAURI_EVENT_PLUGIN_INTERNALS__ = {
        unregisterListener(eventName: string, id: number) {
          eventListeners.get(eventName)?.delete(id);
        },
      };
      (window as unknown as Record<string, unknown>).__NOSTD_E2E__ = {
        invokedCommands,
        emitEvent,
      };
    },
    { openWorkspace, initialTheme: theme, failedCiRun },
  );
}
