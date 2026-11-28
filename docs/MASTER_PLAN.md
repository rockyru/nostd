# nostd — Agent execution manual and engineering master plan

Revision 3.0 | 2026-11-26 | Status: pre-implementation | Owner namespace: `rockyru` | Intended repository: `rockyru/nostd`

**Brand:** nostd (wordmark `nostd.`); **tagline:** Beyond the standard. **Category:** open-source, local-first engineering workspace. Write, build, deploy, monitor and manage. The name references Rust's `#![no_std]` attribute; this desktop application is not intended to compile without the Rust standard library.

## A. READ FIRST — instructions for every coding agent

This is a complete handoff, not a request to build all features in one pass. Preserve the research and requirements in Part II. Part I supersedes older working names, repository layouts, kickoff instructions and bootstrap sequencing where they conflict. Work in independently testable vertical slices. Do not report unexecuted tests as passing. Do not invent provider endpoints or subscription entitlements. Ask the owner only when an actual authorization, irreversible decision, or missing prerequisite blocks progress; otherwise document assumptions and proceed with safe local work.

Owner-confirmed: nostd brand, personal GitHub namespace rather than an organization initially, open-source core, multi-provider AI subscriptions, server management, CI/CD, GitHub workflows. Proposed rather than finalized: Apache-2.0 for original code, Tauri/Monaco architecture, package manager, CI template and exact dependency versions. No domain purchased or trademark clearance established in this document. `nostd.dev` is reported occupied, `nostd` crate already exists, and CLI name may conflict; verify before distribution. Use unique internal crate names and avoid publishing any registry package until cleared.

### Execution policy

- First read this entire file; create `AGENTS.md`, `CLAUDE.md` (a short pointer to AGENTS.md), `docs/STATUS.md`, `docs/adr/`, `docs/compliance/`, `docs/benchmarks/` and `docs/ROADMAP.md`. Keep provider research in this document, not duplicated across agent instruction files.
- Keep a status table of phase, ticket, owner, branch, acceptance criteria, test evidence, blocker and next action. Each agent claims a distinct ticket/worktree; do not overwrite another agent's uncommitted work. No simultaneous edits to shared lockfiles without coordination.
- Review actual diff, run relevant tests, document decisions and stop at each phase gate. Use small conventional commits; never commit credentials, private client data, real host inventories or unredacted provider logs.
- No destructive git commands, force pushes, changes to production systems, billing changes, credential extraction, account rotation, or automatically approving agent requests. No remote repository modification beyond authorized bootstrap and normal reviewed development workflow. No public release, deployment, or paid service activation without owner approval.
- Use local fixture repositories, disposable VMs, mock provider adapters and fake server metrics for tests. Make sample UI clearly identify fixtures. No client/project details from the owner's professional work in public code or screenshots.

## B. GitHub bootstrap — execute on the owner's machine

These commands are an implementation recipe for the coding agent, not actions already performed. Check tool versions and current CLI documentation. Never request the user to paste a token into chat or read private credential stores. Use the official GitHub CLI interactive authentication. The namespace is the personal account `rockyru`; do not create an organization.

```bash
# Run inside a dedicated new project directory; never overwrite existing work.
gh --version
git --version
gh auth status --hostname github.com
gh api user --jq .login
# If not authenticated, ask the owner to run:
# gh auth login --hostname github.com --web --git-protocol ssh
# Confirm the returned login is rockyru. If not, stop remote creation.
gh repo view rockyru/nostd --json nameWithOwner,visibility,url,defaultBranchRef
```

Distinguish a genuine not-found response from authentication/network failures. If repo exists, inspect ownership, default branch, existing files and local remotes; do not recreate or overwrite. If missing, bootstrap local files and initialize Git. Default to a PRIVATE development repository as a reversible safety choice until owner approves public OSS release; if owner explicitly authorizes immediate public publication and the initial tree passes secret/license review, use `--public` instead. Do not silently alter visibility of an existing repository.

```bash
# In verified project directory (only if no repository exists):
git init -b main
# Copy this document to docs/MASTER_PLAN.md before committing.
# Write reviewed README, .gitignore, AGENTS.md and other scaffold files first.
git add -- README.md AGENTS.md CLAUDE.md .gitignore docs
# Add other reviewed scaffold files deliberately; inspect staged diff.
git diff --cached --stat
git diff --cached --check
git commit -m "docs: establish nostd engineering charter"
# Only if the repo truly does not exist and the account is verified:
gh repo create rockyru/nostd --private --source=. --remote=origin --push
# Verify outcome and record URL; do not duplicate creation on ambiguous errors.
gh repo view rockyru/nostd --json nameWithOwner,visibility,url,defaultBranchRef
git remote -v
git status --short
```

If local repository already has an origin, verify it matches intended repository and do not replace silently. If Git identity is absent, ask owner to configure it locally. Enable issues and PR-based development where supported; propose branch protection/rulesets requiring passing CI, no force pushes or branch deletion, and review policy appropriate for a solo maintainer. Availability depends on plan and visibility. Do not make required reviewer rules that lock out the sole maintainer. Record actual settings and limitations. Create labels `phase-0`, `security`, `performance`, `integration`, `blocked`, `good first issue`; use GitHub issues only after confirming the repository and scope. Keep issues free of confidential data. Configure Dependabot for Cargo, npm ecosystem and GitHub Actions after manifests exist; use repository-specific security policies. Do not create cloud resources or deployment secrets during bootstrap.

Official references (verify at execution): https://cli.github.com/manual/gh_repo_create ; https://cli.github.com/manual/gh_auth_login ; https://docs.github.com/en/repositories ; https://docs.github.com/en/actions/security-for-github-actions/security-guides/security-hardening-for-github-actions

## C. Repository and developer experience

Use a monorepo. Start with standard Tauri scaffold at repo root to reduce tooling overhead; extract reusable Rust crates only as justified. The V2 repository layout remains the starting point. Suggested additions:

```text
nostd/
  AGENTS.md
  CLAUDE.md
  README.md
  LICENSE                 # add verified Apache-2.0 text after license ADR
  NOTICE                  # when required by dependencies/attribution
  SECURITY.md
  CONTRIBUTING.md
  CODE_OF_CONDUCT.md
  .gitignore
  .editorconfig
  .github/
    workflows/ci.yml
    workflows/release.yml # disabled/manual until release gate
    dependabot.yml
    ISSUE_TEMPLATE/
    pull_request_template.md
  src/                   # Vue 3 + TypeScript workbench
  src-tauri/             # Rust/Tauri commands, policy and services
  crates/                # nostd-core, nostd-ssh, nostd-agents etc. when needed
  fixtures/              # synthetic only
  tests/
  docs/
    MASTER_PLAN.md
    STATUS.md
    ROADMAP.md
    adr/
    compliance/
    benchmarks/
```

Use current supported Rust stable, Tauri v2, Node LTS and one package manager (pnpm proposed). Pin toolchain and package manager after checking compatibility; commit lockfiles. For macOS Apple Silicon verify `uname -m`, `rustup show`, `rustc -V`, `cargo -V`, `node -v`, `pnpm -v`, `xcode-select -p`. Do not install global dependencies or change machine configuration without approval. Use official scaffolding into a disposable temp directory first if target is nonempty; inspect generated output before copying. Reference: https://v2.tauri.app/start/ and https://v2.tauri.app/start/prerequisites/ .

Define package scripts for `dev`, `build`, `typecheck`, `lint`, `test`, `test:e2e` (once implemented). Document actual invocations in AGENTS.md. Use typed IPC contracts, explicit errors, cancellation and timeouts, no generic arbitrary-command IPC. Vue feature modules lazy-load; Rust supervises child process groups. Avoid excessive polling and global reactive log arrays. Implement a thin core, not an abstract framework for features that do not exist yet.

## D. CI/CD for nostd itself (separate from the product's CI/CD feature)

Create `.github/workflows/ci.yml` once scaffold builds locally. Trigger on pull requests and pushes to main; use workflow concurrency to cancel superseded PR builds, bounded job timeouts and default `permissions: contents: read`. Run frontend frozen-lockfile install, format/lint/typecheck/unit tests/build, Rust formatting (`cargo fmt --all -- --check`), Clippy (`cargo clippy --all-targets --locked -- -D warnings`) and tests (`cargo test --locked`), with the correct manifest/workspace paths. Add a macOS Apple Silicon build on an actually available arm64 runner; verify architecture rather than infer it from label. Use local evidence if hosted arm64 capacity or costs are a blocker. Pin third-party actions to verified full commit SHAs and record version comments; do not invent SHAs. Cache only dependencies and build artifacts with lockfile-based keys. PRs from forks get no deployment secrets or privileged workflows; avoid `pull_request_target` for executing untrusted code. Use sanitized fixtures and offline/mock integration tests in CI. Document skipped checks explicitly, not as success.

Release pipeline: tag-based or manually dispatched after owner approval, version consistency checks, build/test, artifact checksums, SBOM, vulnerability/license checks, signed macOS bundle and notarization if credentials and Apple Developer membership are available. Store signing credentials only in protected GitHub environment secrets; never use personal AI credentials in CI. No unsigned artifact advertised as signed. Publish a draft release first; owner reviews before public publishing. Do not register packages or auto-deploy production. Keep macOS-first; add Windows/Linux runners only after platform acceptance tests.

## E. Multi-agent execution and coordination

Owner may use Codex, Claude Code and Antigravity independently. Suggested human-directed division: Codex for Rust/core/security and tests; Claude for architecture review and implementation planning; Antigravity for Vue workbench, responsive UI and visual checks. These are suggestions, not requirements or subscription authorization. Agents should not automatically call each other using consumer credentials. Use documented provider mechanisms, separate sessions and explicit human handoffs. Example worktree flow (only after bootstrap and baseline commit):

```bash
git worktree add ../nostd-core -b feat/core-spike main
git worktree add ../nostd-ui -b feat/workbench-spike main
# Review status and ownership before merging; do not merge conflicting lockfile changes blindly.
git worktree list
```

Each handoff records goal, branch, changed paths, tests run + outputs, unresolved risks, integration dependencies, and next ticket. Update STATUS on the coordination branch or in the issue rather than simultaneously editing a shared status file from multiple worktrees. Human reviews merge and all privileged operations. No agent should self-approve a production change.

## F. First execution milestone and acceptance report

Phase 0 is the only default authorized implementation scope of this handoff. Begin with repo bootstrap, current provider/OSS license research and minimal Tauri/Monaco/PTY prototype; then disposable SSH and sandbox GitHub read-only spikes and fake agent adapters. Ask user to personally authenticate for subscription tests; if unavailable record BLOCKED and continue mock testing. No real production access. Compare with Zed/Lapce and relevant agent workspaces at exact versions using Part II benchmark protocol. Decide go/no-go on Tauri foundation before committing to larger UI or public releases.

Minimum report: actual repo URL and visibility; branch and commit; installed tool versions; ADRs and license inventory; exact build/test commands and results; screenshots of actual running prototype only; memory metrics with methodology and raw records; provider eligibility/billing evidence or blockers; host-key and SSH tests; GitHub permission/rate-limit handling; next prioritized tickets. If no authentication or macOS runner, state that explicitly. No fictional output. For subsequent phases follow Part II Section 9 and Section 20, with owner-approved phase progression.

## G. Ready-to-paste kickoff prompt

> Read the complete nostd master plan. Follow Part I as controlling agent instructions and Part II as requirements and research. Bootstrap a local monorepo and, after verifying the authenticated GitHub account is rockyru, create or reuse rockyru/nostd following the safe visibility and credential rules. Do not create a GitHub organization. Implement Phase 0 only, with a buildable macOS-first prototype, reproducible tests, mock provider adapters, disposable SSH and read-only GitHub spikes, and documented provider/OSS review. Add CI after local tests pass. Do not publish, deploy, or use real production credentials. Keep AGENTS.md, status, ADRs and raw benchmark evidence current. Stop at the phase gate and report what actually worked, what was blocked, and the next smallest implementation slice.

---

# Part II — Full retained V2 research and engineering specification

The following is the original V2 plan, retained for completeness with working-name/status references updated. Its dated research is not freshly verified in V3. Where older kickoff prompts differ, Part I controls. All security and provider eligibility gates remain mandatory.

# Open-source engineering workspace — Research, PRD and engineering master plan (v2)

**Research date:** 2026-11-26 | **Status:** proposed, pre-implementation | **Working name:** nostd (owner-selected; clearance pending) | **Revision:** 2.0 — IDE + AI + DevOps

## 0. Revision guide and controlling decisions

This revision preserves the original provider research and editor specifications while expanding the product into an open-source, project-centric engineering workspace: write, build, deploy, monitor and manage. Sections 14–20 specify the new DevOps modules. Section 9 is the controlling implementation sequence; previous editor-only scope is superseded by this revision. All new designs are proposals, not implemented features. Existing provider research is retained as dated research, not newly verified during this revision.

- User-confirmed direction: open-source core, existing AI subscriptions, server management, CI/CD and GitHub workflows.
- Proposed license: Apache-2.0 for original code, subject to dependency review; a copyleft fork may require a different license.
- Proposed architecture: modular desktop workbench, local-first, agentless SSH initially, GitHub Actions as execution backend, lazy-loaded modules.
- First useful release: editor/terminal, SSH/SFTP, server dashboard, Git/GitHub and safe workflow controls; provider integrations progress independently.
- No production credentials or production changes during feasibility tests. No mandatory vendor account, telemetry, or AI subscription.

## 1. Executive decision

Build a local-first, macOS-first developer workspace that lets developers use their existing eligible AI coding subscriptions without a mandatory additional AI subscription. Unify local development, remote infrastructure, GitHub and deployment operations under the same project model. The primary user is a developer with a 24 GB Apple Silicon Mac, multiple repositories, and Claude Max / ChatGPT Plus subscriptions who may also use Google AI Pro. Reduce editor overhead, not just move it into hidden subprocesses.

**GO:** personal proof of concept. **Conditional GO:** commercial distribution, after provider-specific review and actual authentication/billing tests. Do not claim every subscription can be used through arbitrary APIs. The product is an editor and user-directed agent client, not an inference reseller or quota bypass service.

### Evidence labels
- Documented: supported by the linked official documentation inspected on the research date.
- Proposed: engineering or product decision, not implemented.
- Unverified: requires experiments, legal/provider confirmation, or current documentation at implementation time.

## 2. Product requirements

### Problem
Electron-based editors, extensions, language servers, agents and development processes compete for memory. Developers already pay for coding agents and may want a single workspace rather than another subscription. Existing editors such as Zed already integrate external agents, so subscription reuse alone is not a defensible differentiator.

### Target users and outcomes
- Solo developers: open projects quickly, run existing coding agents and review changes in one workspace.
- Multi-project developers: see and control resource consumption, suspend unused services and reopen sessions reliably.
- Frontend engineers: preview responsive applications, inspect browser errors, and attach screenshots to agent requests.
- Later: teams with separately authorized accounts, explicit project policies and isolated worktrees.

### MVP features
1. Open a folder; tree, search, tabs, split editing, save, reload and recover unsaved buffers.
2. Monaco editing, themes, keyboard shortcuts, command palette, basic diagnostics and diff viewer.
3. Integrated terminal with resize, interrupt, scrollback and independent sessions.
4. Provider settings, installation detection, authentication instructions and explicit subscription/API billing labels.
5. Codex structured integration where eligible; Google Antigravity ACP; official Claude Code terminal.
6. Agent sessions per project; cancellation, permission prompts, errors, explicit context selection, review changes.
7. Git status, diff, branch and worktree creation; no automatic commit/push by default.
8. Resource dashboard, process ownership, idle shutdown, bounded logs, safe recovery.
9. Local settings, no account required for editor itself, no mandatory telemetry.

### Expanded MVP scope
10. SSH connection profiles, host verification, remote terminals and SFTP; read-only Linux health dashboard.
11. GitHub repository binding, PR and workflow-run browsing, logs, explicit dispatch and rerun controls.
12. Project environments, deployment history and configurable health checks; production gates and audit events.

### Not in MVP
Full VS Code extension compatibility; custom LLM training; cloud inference gateway; autonomous cross-provider routing; shared subscription pools; hosted CI execution; marketplace; collaboration; Windows/Linux releases; proprietary browser engine; custom autocomplete model; automated root administration; full database GUI; Kubernetes management; general-purpose cloud hosting control plane; remote agent installation. Full remote editing/LSP and advanced infrastructure managers follow the core release.

## 3. Provider research and compliance

### OpenAI / ChatGPT Plus and Pro
**Documented:** Sign in with ChatGPT has a plan-usage authorization flow for eligible requests in open-source and locally hosted applications. Identity-only sign-in is different. Codex App Server can be configured for authorized plan inference. Paid or remotely hosted offerings should use the published interest form rather than assume eligibility. Authorization does not import the user's ChatGPT conversation history.

**Design:** start with the official Codex CLI in a PTY; separately spike native App Server integration. Follow the current registration, stable per-host identifier, OAuth lifecycle, account selection, supported models, error handling and UI guidelines. Never scrape private endpoints or copy Codex credential files. Store only credentials issued directly to this application under the documented flow, in OS secure storage. On quota or auth errors, stop and display the provider's state; never silently switch to metered API billing.

Sources:
- https://developers.openai.com/siwc/token-sharing-open-source
- https://developers.openai.com/siwc/token-sharing-open-source/sign-in
- https://developers.openai.com/siwc/token-sharing-open-source/codex-app-server
- https://developers.openai.com/siwc/token-sharing-open-source/preview-limitations
- https://github.com/openai/codex

### Anthropic / Claude Pro and Max
**Documented:** Anthropic distinguishes running its original Claude Code program from building another application that authenticates using Claude consumer credentials. Embedding or launching Claude Code as a product feature is subject to its commercial conditions, including retaining the original binary and sign-in options and leaving account usage and payment directly with the user. A custom consumer OAuth integration, credential collection or subscription inference proxy is not permitted. API-based product integrations have their own billing and terms.

**Design:** use either a normal interactive terminal or direct invocation of the user-installed, unmodified official `claude` binary (`claude -p --output-format stream-json --verbose --include-partial-messages` with `--session-id` / `--resume`) for user-initiated prompts, subject to Anthropic's commercial terms and conditions. Let the user sign in directly via the official CLI (`claude auth` / interactive login). Do not intercept its tokens, use `--bare`, scrape interactive terminal buffers, hide provider controls, or bypass commercial conditions. For metered API integration, use explicitly opted-in API billing under applicable terms.

Source: https://code.claude.com/docs/en/legal-and-compliance (commercial agreements; authentication and credential use).

### Google / Google AI Pro and Ultra
**Documented:** Antigravity provides an editor ACP interface through `agy acp`; the current guide identifies protocol v1 over stdio. It supports Google account sign-in and other authentication methods. Model and quota entitlements vary by plan and surface. Google's FAQ separately restricts wrapping headless CLI usage in third-party agents/applications and automated account rotation under consumer plans.

**Design:** implement a genuine interactive ACP editor client, with user-initiated prompts and provider-managed login. Do not use `agy -p` as a backend for Codex, Claude or a generic orchestrator. Do not assume all first-party Antigravity models are available via ACP. Reconfirm whether a distributed/commercial client fits the terms. If uncertain, disable the feature until clarified.

Local smoke test (commands documented by Google):
```sh
agy --version
which agy
agy acp --help
agy acp --login
```
Launch `agy acp` with the chosen project as working directory and communicate over stdin/stdout. Do not treat protocol stdout as terminal output.

Sources:
- https://antigravity.google/docs/ide/extensions/acp
- https://antigravity.google/docs/cli/acp/
- https://antigravity.google/docs/faq
- https://antigravity.google/docs/plans
- https://antigravity.google/docs/install/

### Other providers
Ollama: optional local model endpoint; model licenses and hardware requirements vary. OpenRouter and direct provider APIs: optional metered accounts, not subscription equivalents. Copilot and other agents: defer until specific auth, transport, license and billing paths are validated.

### Compliance matrix
| Provider | Personal MVP | Rich structured integration | Commercial gate |
|---|---|---|---|
| OpenAI | Official CLI | Eligible SIWC + App Server | Confirm paid/distributed eligibility |
| Anthropic | Official interactive CLI | API-key option; consumer structured adapter unverified | Commercial terms and intended integration review |
| Google | Official CLI / interactive ACP editor | Documented ACP | Confirm client distribution and model eligibility |
| Ollama | Local | Local API | Review runtime/model licenses |

No provider approval has been obtained. No actual account tests or charges have been observed. Re-check these policies before every public release and keep a dated compliance decision log. Terms can change.

## 4. Alternatives and market validation

| Architecture | Strength | Tradeoff |
|---|---|---|
| Code - OSS fork | Existing workbench/extensions | Electron remains; Marketplace and branding restrictions |
| Tauri + Rust + Monaco | Fastest path to familiar editor and custom agent UX | System WebView behavior, no full extension host |
| Wails + Go + Monaco | Simple Go service development | Still WebView; GC; no automatic extension compatibility |
| Native Rust / Lapce fork | Potentially lower overhead and existing native editor | More complex UI adaptation; review project maturity and licenses |
| Zed fork / extension | Existing native editor and ACP ecosystem | Copyleft obligations for applicable code; product differentiation |

**Decision:** build a Tauri prototype and benchmark against Zed before committing to a new editor. A Zed configuration may already solve the personal need. A full VS Code port is a rewrite, not a compiler conversion. Monaco provides editing primitives, not a full VS Code workbench or extension host.

Zed supports external agent processes using ACP; this validates the architectural pattern but does not establish blanket permission for our integrations. Zed licensing varies by component (copyleft editor, permissively licensed components such as GPUI); inspect exact pinned commit. Lapce and Code - OSS are alternatives; inspect licenses at selected revisions, including dependencies and trademarks. Do not use Microsoft's extension marketplace without confirming its terms; investigate Open VSX only if implementing an extension host later.

Sources: https://zed.dev/docs/ai/external-agents ; https://github.com/zed-industries/zed ; https://zed.dev/blog/zed-is-now-open-source ; https://github.com/lapce/lapce ; https://github.com/microsoft/vscode ; https://github.com/microsoft/monaco-editor ; https://v2.tauri.app/concept/architecture/ ; https://wails.io/

## 5. System architecture (proposed)

```mermaid
flowchart TD
  UI[Vue + TypeScript workbench] --> IPC[Tauri scoped IPC]
  IPC --> CORE[Rust services / Tokio]
  CORE --> FS[Workspace and files]
  CORE --> PTY[PTY sessions]
  CORE --> LSP[Language server manager]
  CORE --> GIT[Git and worktrees]
  CORE --> SSH[SSH / SFTP service]
  CORE --> GH[GitHub API service]
  CORE --> DEP[Deployment control plane]
  CORE --> OBS[Metrics and logs]
  SSH --> HOST[Remote Linux hosts]
  GH --> ACTIONS[GitHub Actions]
  DEP --> GH
  DEP --> SSH
  OBS --> SSH
  CORE --> SUP[Agent process supervisor]
  CORE --> DB[SQLite metadata]
  CORE --> SEC[OS keychain and permission broker]
  SUP --> C[Codex App Server or official CLI]
  SUP --> A[Claude Code interactive PTY]
  SUP --> G[Antigravity ACP client]
  SUP --> O[Optional API/local adapters]
```

Tauri uses platform WebViews; macOS uses WebKit. It avoids bundling Chromium, not all browser overhead. Keep editor workers local and load UI panels lazily. Separate provider processes from the main UI; crash isolation does not equal security sandboxing.

### Stack and dependencies (candidate choices, pin after spike)
| Layer | Choice |
|---|---|
| Desktop | Tauri v2, Rust stable, Tokio |
| UI | Vue 3, TypeScript, Vite, Pinia; lean design tokens |
| Editor | monaco-editor, workers bundled via Vite |
| Terminal | xterm.js, portable-pty |
| Protocols | ACP JSON-RPC, Codex App Server, LSP, later DAP |
| Search / watch | ripgrep, notify; respect ignore files |
| Git | Git CLI initially; evaluate gitoxide later |
| Storage | SQLite via rusqlite or sqlx; schema migrations |
| Secrets | OS Keychain via audited native binding |
| Parsing | Tree-sitter optional; do not duplicate Monaco parsing unnecessarily |
| Tests | cargo test, Vitest, Playwright for web UI; native smoke tests on macOS |
| Browser | Optional Playwright-managed browser, launched on demand |

### Repository layout
```text
nostd/
  src/                     # Vue workbench
    features/{editor,explorer,terminal,agents,git,github,servers,deployments,observability,settings,resources}/
    stores/
    ipc/
  src-tauri/
    src/
      commands/
      workspace/
      terminal/
      agents/{acp,codex,interactive,supervisor}/
      lsp/
      git/
      ssh/
      github/
      deployments/
      observability/
      security/
      storage/
      metrics/
    capabilities/
  crates/                  # Extract reusable protocol logic only when warranted
  fixtures/                # Fake agents, sanitized repos
  tests/{integration,e2e,security}/
  docs/{adr,compliance,benchmarks}/
```

### Service boundaries
- Workspace service canonicalizes project roots and manages file changes, dirty buffers, conflict notices, atomic saves, symlinks and large file limits.
- Agent supervisor resolves executable paths without shell injection, launches allowlisted programs with explicit working directory and minimal environment, separates stdout/stderr, tracks PID/process groups, handles cancellation and child cleanup.
- Protocol adapters normalize events, not credentials. Preserve provider-specific capabilities and error details. Version-pin and negotiate protocol versions; never assume ACP v2 is supported merely because its spec exists.
- Terminal service uses PTY semantics; avoid piping full-screen interactive CLIs through ordinary line-based subprocesses.
- UI uses scoped IPC, batched updates and virtualized lists. Do not stream huge logs into reactive state.

### Suggested event contracts (internal, not provider wire schemas)
```ts
type Provider = 'codex' | 'claude-terminal' | 'antigravity' | 'local';
type Billing = 'subscription' | 'api-metered' | 'local' | 'unknown';
type SessionState = 'starting' | 'auth-required' | 'ready' | 'running' | 'awaiting-approval' | 'canceling' | 'failed' | 'closed';
interface AgentSession { id: string; workspaceId: string; provider: Provider; billing: Billing; state: SessionState; remoteSessionId?: string; }
interface AgentEvent { sessionId: string; sequence: number; kind: string; payload: unknown; }
```
Rust adapter interface should expose capabilities, start, send user prompt, cancel, respond to approval, shutdown, and optional resume. Claude terminal does not pretend to support structured prompt methods. Validate events at the IPC boundary. Include correlation IDs, bounded queues, protocol timeouts and cancellation tokens.

### ACP flow
1. Spawn documented agent binary and establish JSON-RPC stdio transport.
2. Initialize with supported protocol versions and explicit client capabilities.
3. If auth is required, use agent-supported authentication and provider UI.
4. Create or restore a session with workspace root; pass MCP servers only with consent.
5. Send user prompt; render session updates, file diffs and tool status.
6. Respond to permission requests explicitly; deny unsupported capabilities.
7. Cancel or close; store only allowed session metadata and recover on restart if supported.

Use official protocol schemas rather than inventing field names. Protocol docs: https://agentclientprotocol.com/ and https://github.com/agentclientprotocol/agent-client-protocol . Google currently documents ACP v1; use fixtures for version-specific differences. Codex App Server is a separate transport/schema; do not assume ACP compatibility.

## 6. UX and workflows

Layout: slim activity rail; collapsible explorer; central tabs and editor; optional bottom terminal; right agent panel; status bar with branch, language and process status. Provide command palette and keyboard navigation. Avoid generic decorative AI UI; prioritize legibility, density and native keyboard behavior. Dark/light themes; accessible focus and contrast; scalable text.

Agent panel: provider selector, billing/auth status, per-project thread list, context attachments, streaming output, structured tools, review diff, cancel, permissions and retry. For Claude, show original terminal rather than simulating a native transcript. Never label an unverified account as subscribed.

User-directed handoff: user selects a summarized task, changed files, relevant requirements and explicit destination; preview what will be transmitted; send only after user action and only through supported interface. No automatic fallback on quota or automated chaining of subscription agents. API-funded orchestration may be evaluated separately under appropriate terms.

Git isolation: create one branch/worktree per concurrent task; detect dirty changes before switching; no implicit merge; show diff and tests, then human approves merge. Worktrees are not security boundaries. Enforce approval for destructive operations; avoid deleting worktrees containing unsaved/uncommitted work.

Frontend workspace (later): on-demand local preview, responsive sizes, console/network errors, screenshot capture, explicit agent attachment, Playwright test runner. Browser memory included in total workload measurements. Do not expose preview ports publicly by default.

## 7. Data model and privacy

SQLite tables (proposed): workspaces(id, canonical_path, settings, last_opened); editor_tabs(workspace_id, path, order, cursor); agent_profiles(id, provider, executable, auth_mode, config); sessions(id, workspace_id, provider, external_id, billing, state, timestamps); events(session_id, sequence, kind, redacted_payload, timestamp); approvals(id, session_id, operation, scope, decision, timestamp); tasks(id, workspace_id, worktree, status, summary); metrics_samples(process_group, workspace_id, memory_bytes, cpu, timestamp). Store no raw tokens in SQLite; keychain reference only where provider permits. Prefer session metadata over full transcripts; make transcript retention optional with deletion controls. Bound metrics retention and terminal scrollback. Avoid storing customer source code in logs.

Threats and mitigations:
- Untrusted repository prompt injection: treat files and tool outputs as data; require approval for sensitive actions.
- Path traversal/symlinks: canonical checks and race-aware file operations; workspace-scoped file access.
- Malicious executable/MCP: trust confirmation, explicit path, no automatic installation, separate configs.
- Shell injection: argument arrays instead of interpolated shell commands; intentional user terminal remains interactive.
- Token leaks: redact structured logs, minimize environment, avoid token transfer between agents, OS keychain, no frontend secret exposure.
- WebView compromise: strict CSP, local asset loading, narrow Tauri capabilities, disable arbitrary shell/filesystem IPC.
- Agent subprocess access: OS/process isolation where feasible, provider sandbox controls, no bypass of prompts; clearly disclose limits. Do not claim worktree isolation prevents filesystem access.
- Confidential repositories: explicit provider consent and organizational authorization; do not assume consumer plans satisfy institutional data rules.

## 8. Performance research and benchmark protocol

No validated local benchmark exists. Earlier discussion cited one competitor-run comparison (VS Code 2.78 GB, Antigravity 3.34 GB, Zed 241 MB on a specific repository); original benchmark source and conditions are not independently reverified here, so these numbers are not a product baseline or evidence of expected savings. Measure instead.

Proposed budgets (targets, not claims): editor idle 250–400 MB; editor active workspace under 1 GB; median cold startup under 1 second; no runaway background processes. Targets exclude external agents, language servers, browser and dev servers, which must be separately reported as well as included in total workload memory. Revise targets if baseline indicates they are unrealistic.

### Methodology
- Apple Silicon 24 GB machine; record macOS version, architecture, editor versions, settings, plugins, repo commit, power state, indexing completion, environment and agent version.
- Compare clean VS Code, configured VS Code, Antigravity, Zed and prototype with equivalent features where possible. Record missing feature parity.
- Repos: small TypeScript fixture; medium Vue/TypeScript project; large Laravel/Vue monorepo; use sanitized or public fixtures.
- Scenarios: cold start, warm open, idle after indexing, file open/edit/search, LSP completion, Git diff, one agent task, two independent agent sessions, preview with browser, close/reopen and 30-minute soak.
- Five repetitions minimum; record median and range, p95 when enough samples exist. Separate cold and warm results. Capture task correctness alongside latency.
- Measure process-tree RSS and OS memory footprint where available; RSS can double-count shared pages, so report method and caveats. Observe memory pressure, swap, CPU, startup-to-interactive time, input latency, task completion and orphan processes. Use Activity Monitor, `ps`, `vmmap` or `footprint` where available; automate reproducible sampling with a script.
- Store raw CSV/JSON and benchmark methodology in docs/benchmarks; publish failures as well as wins. Never compare one editor with active agents against another without them as if equivalent.

Example results template:
```csv
editor,version,repo_commit,scenario,run,editor_rss_mb,agent_rss_mb,lsp_rss_mb,browser_rss_mb,total_tree_rss_mb,startup_ms,cpu_pct,notes
```

## 9. Implementation roadmap and acceptance gates (revised)

No promised dates. Scope each phase into independently releasable vertical slices. Provider approval and security gates are independent of the editor and server features. Do not build every panel at once.

| Phase | Deliverable | Exit gate |
|---|---|---|
| 0 | Foundation/license review, Tauri/Monaco spike, provider smoke tests, SSH and GitHub API spike | ADR comparing new build vs fork; actual memory results; authentication/host-key checks in disposable environments |
| 1 | Editor, project registry, PTY, basic Git, local settings | Real Vue/Laravel repo opens, edits and saves; no orphaned processes or arbitrary privileged IPC |
| 2 | SSH profiles, verified hosts, SFTP, remote terminal and read-only dashboard | Disposable Ubuntu VM tests, interrupted transfer recovery, credential redaction, no implicit privilege elevation |
| 3 | GitHub integration, repository and PR views, Actions read-only run/log views | Private test repo with minimal permissions, pagination, cancellation, rate limit handling, revoked token recovery |
| 4 | AI integration: interactive Claude terminal, eligible Codex, Antigravity ACP, approval controls | Actual account and billing tests; denied actions honored; unsupported providers explicitly disabled |
| 5 | CI/CD and environments, dispatch/rerun, deployment history, health and rollback controls | Sandbox staging deploy, protected environment checks, explicit production approval, tested rollback runbook |
| 6 | Advanced infrastructure: systemd, Nginx, SSL, Docker, cron, database and firewall tools | Read-only defaults, operation-specific permissions, backups and destructive-action tests |
| 7 | User-directed AI diagnostics, sanitized log attachments, proposed fixes | No secret exposure, no automatic privileged actions, human-reviewed diffs and pipeline execution |
| 8 | LSP, remote development, browser tooling, resource budgets and performance tuning | Comparable benchmarks and remote disconnect/recovery tests; no unsaved work lost |
| 9 | Open-source distribution, signed macOS builds, contributor docs, extension design | License inventory, SBOM, security policy, signed releases; other OSes after stability |

Basic LSP can be delivered earlier if required for daily editing. Retain original feasibility checklist in Section 12, expanded by Section 20. No broad write access to production systems is required for the first release.

## 10. MVP backlog and release tests

| ID | Priority | Work item | Done when |
|---|---|---|---|
| POC-01 | P0 | Provider terms ledger | Each path and blocker documented |
| POC-02 | P0 | Baseline editors | Raw comparison measurements saved |
| POC-03 | P0 | Tauri + Monaco | Editor boots and workers operate |
| CORE-01 | P0 | Workspace service | Open/save/watch with path tests |
| CORE-02 | P0 | PTY supervisor | Resize, interrupt, exit, cleanup pass |
| AI-01 | P0 | Claude interactive terminal | User login and task complete |
| AI-02 | P0 | ACP client | Google init, prompt, approvals, cancel pass |
| AI-03 | P0 | Codex | CLI works; eligible App Server spike recorded |
| AI-04 | P0 | Billing UX | Unknown/auth/quota states explicit; no silent API fallback |
| SEC-01 | P0 | Permission and IPC tests | Traversal, injection and secret leak tests pass |
| GIT-01 | P1 | Diff/worktrees | Concurrent changes isolated and reviewed |
| LSP-01 | P1 | TS/PHP language services | Diagnostics/completion validated |
| PERF-01 | P1 | Process monitor | Per-workspace metrics and cleanup tested |
| UX-01 | P1 | Session recovery | Reopen without losing local dirty buffer |
| WEB-01 | P2 | Preview and browser tooling | On-demand browser, explicit attachments |
| REL-01 | P2 | Distribution | Signed build, notices, provider compliance gate |

### Test plan
Unit: paths, config validation, event mapping, state machine, redaction, migrations. Integration: fake ACP/App Server processes, fragmented messages, invalid JSON, stderr flood, out-of-order events, timeout, cancellation, restart, permission denial. Native: PTY resize/interrupt, sleep/wake, multiple windows, crash recovery, Unicode/IME, clipboard, large file handling, file watcher loops. Security: symlink escape, injection, untrusted MCP configuration, leaked credentials, malicious workspace. Billing: verify account mode and provider dashboards before/after controlled tests; never intentionally exhaust quota. UI: keyboard-only flows, contrast, responsive panels, diff review. Release: license inventory, code signing, update integrity, privacy controls, no hidden telemetry.

## 11. Commercial strategy and risks

Positioning: resource-efficient multi-agent development workspace, built around existing eligible tools and local ownership. Compete on resource transparency, native-feeling UI, frontend workflow, safe context handoff and isolated tasks. Do not market as unlimited AI or a universal subscription gateway.

Potential model: free local editor, paid non-inference features or support only after confirming provider terms; separate API charges directly to user; no reselling accounts. Open-source core is a user-confirmed requirement. Apache-2.0 is the proposed license for original code, subject to dependency and provider review. Cost categories: engineering time, signing/distribution, support, optional hosting and explicitly metered APIs. No business case or revenue is validated yet.

| Risk | Mitigation / gate |
|---|---|
| Provider terms change | Feature flags, dated policy reviews, disable affected adapters |
| Paid distribution not eligible | Obtain approval or offer permitted CLI/API alternatives |
| Subscription quotas shared across tools | Display actual provider limits when available; no fabricated counters |
| WebView editor overhead | Benchmark before scaling; consider native fork if needed |
| Existing competitors already sufficient | Compare real workflows and interview target developers |
| Extension expectations | Explicitly document unsupported VS Code extensions |
| Agent writes unsafe code | Approval, diff, tests, Git rollback, provider sandbox |
| Project confidentiality | User consent, data minimization, organization policy |
| Solo developer scope creep | Focus on P0 gates, defer marketplace and cloud |

## 12. Handoff instructions for Codex / Claude Code

Copy this document into a fresh repository as `docs/MASTER_PLAN.md`. Keep it as the product/architecture reference; create a shorter AGENTS.md with repository-specific commands and coding rules after scaffolding. Do not start implementing all phases at once.

Suggested kickoff prompt:

> Read docs/MASTER_PLAN.md. Implement only Phase 0 and the minimal P0 scaffold. First inspect current official provider docs and installed tool versions. Record assumptions, exact sources, dependency licenses, and blockers in docs/adr and docs/compliance. Build a macOS Apple Silicon Tauri v2 + Vue 3 + TypeScript + Monaco prototype with an interactive PTY and a fake-agent test harness. Implement a documented ACP v1 client spike for the official Antigravity binary; do not extract credentials or use headless subscription orchestration. For Claude use only the official interactive terminal. For Codex use official CLI first and only implement native plan integration if the documented eligibility requirements are satisfied. No production credentials, no automatic metered billing, no public distribution. Add tests for path validation, cancellation, process cleanup, malformed messages, permission denial, and redacted logs. Run measurements and save raw results. End with a clear go/no-go report and the smallest next backlog. Do not claim tests or benchmarks you have not executed.

### Definition of done for the spike
- [ ] Official auth flows verified on user's actual accounts
- [ ] Billing modes recorded and no unexpected charges observed
- [ ] Provider conditions reviewed for intended use
- [ ] Tauri/Monaco proof works on macOS WebKit
- [ ] ACP interactive session, cancellation and permission flow tested
- [ ] Claude official terminal tested
- [ ] Codex CLI and eligible native pathway assessed
- [ ] Baselines measured with comparable workloads
- [ ] Security boundaries and subprocess cleanup tested
- [ ] Decision recorded: build new editor, extend existing editor, or stop

## 13. Research status and open questions

The provider documentation and key architecture sources above were checked on 2026-11-26. Other linked repositories and proposed libraries are reference candidates; exact versions, licenses, installation commands and current APIs must be checked during the spike. No actual implementation, provider account access, commercial approval, or independent performance benchmark was performed. The owner selected nostd in revision 3; no final price or deadline has been selected. Open-source distribution is the goal; Apache-2.0 is proposed but not finalized. All estimates and thresholds are provisional. Provider-dependent distribution remains gated by applicable terms; independent editor and DevOps modules may be released after their own license and security gates.


## 14. DevOps product requirements and module boundaries

### Product positioning
An open-source engineering operating system in the product sense, not a replacement OS: a lightweight desktop control plane for code, agents, servers and delivery pipelines. Project identity is the common thread linking local repositories to remote environments. Avoid duplicating CI runners or creating a hosted infrastructure service in MVP.

| Module | Core release | Later expansion |
|---|---|---|
| Server inventory | Profiles, labels, environment links, connection status | Groups, inventory import, cloud provider adapters |
| Remote access | SSH, terminal, SFTP, verified host keys | Jump hosts, port forwards, remote editor and LSP |
| Health | CPU, RAM, disk, uptime, basic network and service status | Historical telemetry, optional monitoring agent |
| Services | Read-only systemd status and bounded journal logs | Start/stop/restart, Nginx validation, cron and firewall controls |
| Containers | Read-only Docker/Compose status | Logs, lifecycle, images and volumes, approved destructive operations |
| Databases | Connection profiles and connectivity checks (later) | Query console, schema browsing, backups, read-only default |
| GitHub | Repos, PRs, Actions runs, logs, workflow dispatch | Issues, releases, security alerts, environment management |
| Deployment | Environment bindings, health checks, history | Rollback orchestration, artifact promotion, other providers |
| AI DevOps | Explicitly selected sanitized diagnostic context | User-approved fix proposals, no autonomous production control |

### Workbench UX
Activity rail: Projects, Explorer, Search, Git, AI, Servers, Pipelines, Deployments, Settings. Main canvas supports editor, terminal, server overview, file transfer, run logs and pipeline DAG tabs. Context bar shows selected project, branch, environment and connection. Production uses clear persistent textual labels, distinct styling and approval prompts; do not rely on color alone. Module-specific panels mount only when opened. Background monitoring is opt-in per host; pause polling on sleep or inactivity. Use bounded logs, virtualization, reconnect controls, accessible keyboard navigation and clear offline/stale states.

Primary workflows:
1. Open project -> select environment -> connect SSH -> inspect health/logs -> explicitly approve a permitted service action.
2. Edit workflow YAML -> local validation -> diff review -> commit/push -> view GitHub run -> inspect failure -> rerun only after approval.
3. Select failed job and relevant code -> redact logs -> user attaches to eligible AI session -> review proposed patch -> test -> PR -> protected deployment.
4. Switch projects without closing unsaved buffers; stop idle owned processes, not production services.

## 15. Server management engineering specification

### SSH and SFTP
Use the system OpenSSH client as first implementation to reuse ssh-agent and familiar configuration; evaluate `russh`/`russh-sftp` when structured transfers or connections justify added complexity. Test key formats, encrypted keys, agent authentication, ProxyJump and connection cancellation. Do not bypass known_hosts checks. First-use trust must display fingerprint and require user verification; changed keys block connection pending explicit review. Keep separate host identities for staging and production. Do not forward SSH agents by default. Never store private keys in project files, SQLite or frontend state. Prefer existing ssh-agent/keychain; store password references only if truly needed.

SFTP supports browse, upload/download, rename, mkdir, safe editing, progress/cancel, conflict checks and temporary-file + rename where supported. Detect remote modifications before overwrite; preserve file mode when applicable; do not claim atomicity across filesystems. Confirm destructive actions, protect system paths, handle symlinks and permission errors. No recursive delete in first release. For remote config edits, show diff, validate configuration, preserve backup and require approval before activation.

### Agentless Linux metrics
Collect bounded read-only metrics via fixed, versioned command templates or structured `/proc` reads on supported Linux hosts. CPU usage requires deltas over time; distinguish available memory from free memory; define disk mount exclusions; timestamps and stale-state indicators are mandatory. Start polling only for explicitly connected/monitored hosts, with configurable cadence (proposed 10–30 seconds foreground, slower background or disabled), concurrency limits, backoff and timeouts. Avoid streaming secrets from process arguments or environment. Never use local `sysinfo` to represent remote metrics without a remote collector.

Services and logs: use allowlisted `systemctl`/`journalctl` operations, bounded output, time ranges, cursor pagination where supported and per-service capability discovery. Read-only status first. Later support service restart through a narrow sudoers policy approved by the server administrator; no unrestricted sudo/root credential storage. Nginx configuration validation must precede reload; retain backup and handle validation failure without applying changes. SSL renewal is a separate approved operation, not implied by viewing expiry. Docker socket access is privileged (often root-equivalent); use explicit opt-in and avoid exposing the socket on public TCP.

Remote development: phase 8 may install a signed, versioned helper only with explicit authorization. Alternatively run remote LSP/build tools over SSH. Define protocol, architecture detection, upgrade/uninstall, resource limits, reconnect behavior and isolation. Remote port forwarding binds to loopback by default; never expose a dev server publicly without an explicit decision. Do not kill remote processes the IDE did not create.

### Candidate stack
OpenSSH / russh; portable-pty; SFTP; Tokio timeouts and cancellation; Bollard for approved Docker integrations; sysinfo for local process metrics; optional later Rust collector; SQLite metadata; OS keychain. Validate current crate APIs, licenses and platform behavior during the spike.

## 16. GitHub, CI/CD and deployment specification

### Authentication and capabilities
For the prototype, use user-installed `gh` CLI with its own login or a separately authorized fine-grained token stored securely. For distributed product evaluate GitHub App user authorization and installation permissions, or OAuth where appropriate; do not embed a client secret in a desktop binary. Use device flow only for supported registrations. Respect org SSO, repository permissions and installation scope. Separate read permissions from write operations and environment approval. A GitHub account does not imply permission to deploy production. Never retrieve secret plaintext from GitHub; secrets APIs expose metadata and accept encrypted values, not existing secret values. Defer secret writing until encryption, permission and UX tests pass.

### GitHub Actions adapter
Support repository/workflow discovery, workflow run and job pagination, logs/artifacts with size caps, status and conclusion, branch/commit metadata, run links, manual workflow dispatch and rerun/cancel for permitted workflows. The workflow must support the relevant trigger and repository permissions. Poll with ETags/backoff where supported; GitHub API rate limits and transient errors must be surfaced. Signed or temporary artifact/log URLs must not be persisted or sent to agents. Use local YAML validation plus `actionlint` candidate; use `act` only as optional local simulation, not proof of hosted runner equivalence. The pipeline visualization derives from workflow `needs` and observed jobs; dynamic matrices/conditions may only be partially resolved before execution.

### Deployment control plane
GitHub Actions executes builds and deployments. The desktop app tracks desired environment, authorized workflow, revision, run ID, artifacts, health status and audit events. It must not mark deployment successful solely because workflow dispatch succeeded. Reconcile with workflow status, configured environment/deployment records and application health checks. A completed job is not proof of service health. Production approval is enforced through provider environment rules where available plus local confirmation; local UI must not bypass server/GitHub policy. If a required external protection rule is missing, block or clearly flag the operation according to project policy.

Recommended pipeline: lint -> tests -> dependency/security scan -> build immutable artifact -> staging deploy -> integration/health checks -> provider approval -> production deploy -> verification. Use minimal runner permissions, pinned third-party actions (prefer commit SHA), protected branches, concurrency groups and environment-scoped credentials. Avoid executing untrusted pull-request code with privileged secrets; review `pull_request_target` use. Prefer OIDC short-lived cloud credentials where supported. Never put SSH keys or database passwords in workflow YAML. Workflow generation creates a proposed diff; no silent push or workflow modification.

### Rollback and state machine
Proposed internal states: draft, requested, dispatched, running, awaiting_approval, verifying, succeeded, failed, canceled, unknown, rollback_requested, rolled_back. Persist external IDs and reconcile on restart. Use operation IDs and duplicate-click prevention; on ambiguous dispatch response reconcile rather than blindly retry. Rollback invokes an explicitly configured, tested workflow or runbook with known previous release/artifact. Database migrations may be irreversible; do not promise automatic rollback. Require migration compatibility or recovery plan, backups, and approval. Keep audit records of requester, environment, revision, workflow/run, action, outcome and timestamp (never secrets).

### Official implementation research references (new, not independently rechecked in this revision)
- GitHub REST Actions: https://docs.github.com/en/rest/actions
- GitHub workflow syntax: https://docs.github.com/en/actions/writing-workflows/workflow-syntax-for-github-actions
- GitHub deployment environments: https://docs.github.com/en/actions/deployment/targeting-different-environments/managing-environments-for-deployment
- GitHub API authentication: https://docs.github.com/en/rest/authentication
- GitHub CLI: https://cli.github.com/
- OpenSSH: https://www.openssh.com/manual.html
- Docker Engine API: https://docs.docker.com/reference/api/engine/
- actionlint: https://github.com/rhysd/actionlint
- act: https://github.com/nektos/act

## 17. Unified project model, IPC and persistence

Proposed versioned project configuration (illustrative, no actual credentials or repository ownership claims):

```yaml
schema_version: 1
project:
  name: Example Laravel + Vue app
  repository: example-org/example-app
environments:
  development:
    type: local
  staging:
    type: ssh
    server_ref: staging-host
    path: /var/www/example
    branch: develop
    workflow: deploy.yml
    workflow_ref: develop
    health_url: https://staging.example.com/health
  production:
    type: ssh
    server_ref: production-host
    path: /var/www/example
    branch: main
    workflow: deploy.yml
    workflow_ref: main
    approval_required: true
    health_url: https://example.com/health
services: [nginx, php-fpm, mysql, redis]
ci:
  provider: github-actions
agents: [codex, claude-terminal, antigravity]
```

Treat repository-supplied configuration as untrusted until locally approved. Resolve server_ref from trusted user settings; never allow an arbitrary repository to select production credentials or override approvals. Validate schema, paths, branch/ref, allowed operations, host bindings and health URLs. Keep credentials local and out of exported configuration. Support import/export of sanitized project definitions.

Additional SQLite entities: projects, environments, server_profiles, host_trust, repository_bindings, workflow_runs, deployment_records, health_samples, remote_sessions, transfer_jobs, operation_audit, policy_decisions. Store credential references only; scope by workspace and environment. Migrate transactionally, cap retention, use indexes on project/time and external run IDs. No full remote logs by default. Use per-project storage paths with explicit deletion/export controls.

Internal contracts (not GitHub or SSH wire schemas):

```ts
type EnvironmentKind = 'local' | 'staging' | 'production' | 'custom';
interface Environment { id: string; projectId: string; kind: EnvironmentKind; serverRef?: string; repositoryRef?: string; approvalRequired: boolean; }
interface OperationRequest { id: string; projectId: string; environmentId: string; capability: string; targetId: string; parameters: unknown; }
interface OperationEvent { operationId: string; sequence: number; status: string; timestamp: string; redactedPayload?: unknown; }
interface HealthSample { serverId: string; observedAt: string; cpuPct?: number; memoryAvailableBytes?: number; diskUsedBytes?: number; stale: boolean; }
```

Rust service boundaries: ProjectRegistry; CredentialBroker; SshSessionManager; RemoteFileService; HostMetricsCollector; GitHubClient; WorkflowService; DeploymentController; PolicyEngine; AuditStore. Each has typed commands, explicit scopes, cancellation and bounded events. Keep provider transport separate from UI. Use feature flags and dependency injection with fake SSH/GitHub adapters. No generic privileged `execute(command)` IPC exposed to agents. User-operated terminal remains separate from structured automation; explain that terminal access itself carries the user's privileges.

## 18. Security, AI diagnostics and resource management

Threat model additions: malicious repository config and workflow logs; SSH MITM; compromised host; leaked deployment credentials; destructive service commands; stale/incorrect target; workflow supply-chain compromise; prompt injection in logs; untrusted remote output; excessive polling and runaway processes.

Controls:
- Explicit project/environment binding and host-key verification; no silent target switch.
- Operation-scoped authorization and exact target preview; confirmation binds to immutable operation details and expires. Recheck remote/GitHub permissions before execution.
- Read-only default, no auto root escalation, no implicit forwarding or public listener, no agent access to keychain.
- Redact credentials before storage or transmission; allowlist diagnostic context, preview outbound attachments, require consent. Redaction is best-effort, not a guarantee: avoid sensitive logs entirely when uncertain.
- Treat logs/configs as data, never agent instructions. AI proposes commands/diffs but cannot execute protected actions via unrestricted terminal or inherited credentials. Use separate restricted agent workspace and environment; disable production credential access. If enforcement cannot be guaranteed, do not give agent shell access in production contexts.
- Use provider-managed approvals and branch protection; local app is not a replacement for server authorization.
- Audit non-secret operation metadata; local audit log is not tamper-proof. Enterprise tamper-evident remote auditing deferred.
- SSH commands use fixed templates/validated arguments, safe remote quoting and no untrusted shell interpolation; test hostile filenames and service names.
- Lazy start UI modules and collectors; cap concurrent SSH sessions and log streams; stop owned subprocesses gracefully; never suspend an active deployment or kill externally owned processes to meet a memory target.

Performance extension: add benchmark scenarios for five saved hosts (disconnected), one live SSH host, three polled hosts, large workflow log, SFTP transfer, concurrent agents + build, and background project switch. Compare with equivalent tools separately and combined; report total process-tree memory, CPU, network, remote overhead and startup. Proposed core idle target remains 250–400 MB; active editor target <1 GB excluding external agents/LSP/browser, but also report full workload numbers. These are hypotheses, not results.

## 19. Open-source strategy and reference projects

Open-source core is a requirement. Prefer Apache-2.0 for newly written code (explicit patent grant); final decision after dependency/fork review. Preserve attribution and notices. GPL/AGPL code cannot simply be copied into an Apache-licensed combined derivative; assess linking, distribution and network obligations with appropriate legal review. Merely invoking a separate CLI does not automatically settle all licensing or provider terms. Maintain SPDX identifiers, SBOM, dependency inventory, NOTICE, CONTRIBUTING.md, SECURITY.md, CODE_OF_CONDUCT.md, issue templates, architecture decision records, reproducible build instructions and signed release artifacts. No mandatory account or telemetry; optional donations/support or paid services only if provider terms permit. Public code must contain no client secrets, customer records or private repository details.

| Reference | Research purpose | License status / gate |
|---|---|---|
| https://github.com/zed-industries/zed | Native editor, ACP, performance | Component-specific; inspect pinned revision |
| https://github.com/lapce/lapce | Native editor and remote development | Apache-2.0 reported; verify revision |
| https://github.com/athasdev/athas | Lightweight editor + agents | AGPL reported; verify architecture and revision |
| https://github.com/ferxalbs/rainy-aether | Tauri/Monaco editor | Review license before reuse |
| https://github.com/goddard-ai/goddard | Native worktrees/agents | GPL reported; verify revision |
| https://www.bibcode.dev/ | Agent session UX | MIT reported; locate exact source and verify |
| https://padu.dev/ | Multi-agent ACP | Verify source availability and license |
| https://github.com/pthsoon/pandacodeCLI | Agent adapters and workspace | Reported custom terms; inspect before reuse |
| https://github.com/coollabsio/coolify | Deployment UI and infrastructure | Inspect license and integration boundary |
| https://github.com/Dokploy/dokploy | Deployment orchestration | Inspect license and integration boundary |
| https://github.com/Eugeny/tabby | SSH and terminal UX | Inspect dependencies and license |
| https://github.com/jesseduffield/lazygit | Git workflows | Inspect license |
| https://github.com/jesseduffield/lazydocker | Docker workflows | Inspect license |
| https://github.com/cli/cli | GitHub operations | Inspect license and auth behavior |
| https://github.com/henrygd/beszel | Lightweight monitoring | Inspect license and remote agent design |

These links are research candidates from prior discussion, not an independently executed audit. Compare buildability, activity, license, memory, extension model, agent support, SSH capability and integration effort at exact commits. Choose one of: new permissively licensed Tauri app; compatible fork with required license; reuse independent tools through documented interfaces. Do not copy code before gate. The differentiator is integrated project lifecycle and resource-aware operation, not simply multi-agent support.

## 20. Expanded backlog, tests and coding-agent handoff

| ID | Priority | Acceptance criterion |
|---|---|---|
| OSS-01 | P0 | Reference repo and dependency license matrix at pinned commits; architecture ADR |
| PROJ-01 | P0 | Versioned project schema, trusted environment bindings, sanitized export |
| SSH-01 | P0 | Verified known host, changed-key rejection, cancellation, agent/keychain auth |
| SSH-02 | P0 | Interactive remote PTY, resize, reconnect status, no implicit forwarding |
| SFTP-01 | P0 | Browse and safe transfer, conflict/error recovery, protected paths |
| OBS-01 | P0 | Read-only Linux metrics, stale/error state, bounded polling |
| GH-01 | P0 | Auth, repo selection, permission denial, token revocation and rate limits |
| GH-02 | P0 | Workflow runs/jobs/logs with pagination and output caps |
| CI-01 | P1 | YAML diagnostics, DAG, manual dispatch with explicit inputs and approval |
| CI-02 | P1 | Rerun/cancel, ambiguous response reconciliation, duplicate-click protection |
| DEP-01 | P1 | Environment gate, staged release, health verification, audit history |
| DEP-02 | P1 | Tested rollback workflow with migration caveats and human approval |
| SEC-02 | P0 | Agents cannot access production credentials or bypass protected operations |
| INFRA-01 | P2 | Read-only service/container views; approved mutations tested separately |
| AI-OPS-01 | P2 | Sanitized diagnostic context, user review, no unattended production execution |
| PERF-02 | P1 | Full workspace benchmarks with SSH/logs/agents and published raw results |
| REL-02 | P1 | OSS notices, SBOM, contributor/security docs, signed build |

Testing: use disposable Linux VM/container where systemd tests are realistic, a private sandbox GitHub repo, synthetic log fixtures and fake provider responses. Test wrong host keys, timeouts, disconnects mid-transfer, Unicode and hostile paths, permission-denied commands, log injection, rate limits, dispatch failures, workflow cancellation, revoked authorization, crash/restart reconciliation, failed health checks, rollback failure, migration incompatibility and agent attempts to access credentials. Confirm no actual production access during automated tests. Separate read-only and mutation integration suites. Publish documented manual test steps for actual AI accounts, never share account credentials.

### Updated kickoff prompt (supersedes the narrower Section 12 prompt)

> Read docs/MASTER_PLAN.md in full, including the v2 controlling roadmap in Section 9 and Sections 14–20. Build only Phase 0. Inventory the proposed open-source reference projects at exact commits and document licenses, architecture, maintenance and reuse constraints. Compare Tauri/Monaco with an existing native editor foundation. Create a minimal macOS Apple Silicon workbench with project registry, editor and PTY, a disposable SSH host verification/read-only metrics spike, and a sandbox GitHub repository/workflow-read spike. Preserve the original provider eligibility and authentication tests, using only documented interactive mechanisms and actual user authorization. No production credentials, no automated subscription orchestration, no hidden API charges, no unrestricted privileged command interface. Record measured memory/CPU, dependencies, raw test results, blockers, and architecture decision records. Implement fake adapters and security tests before enabling writes. End with a prioritized Phase 1–2 backlog and go/no-go recommendation. Do not claim anything was tested if it was not executed.

### Release gates
- [ ] License and dependency decisions recorded; no incompatible copied code.
- [ ] Original provider proof-of-concept acceptance checklist completed or unsupported adapters disabled.
- [ ] SSH trust, credential isolation and remote read-only behavior tested.
- [ ] GitHub auth and read-only workflows validated against a sandbox repository.
- [ ] Production policies, dispatch reconciliation and rollback tested before enabling mutation features.
- [ ] Local and full-workload performance data published with caveats.
- [ ] Open-source build, security reporting, attribution and signed distribution documented.

Revision limitations: no fresh provider/legal research or hands-on tests were performed for the v2 additions; architecture choices, license recommendations, estimates and acceptance targets remain proposed. The linked project licenses and API capabilities must be checked at implementation time. The user confirmed the expanded scope and open-source direction, not a particular license, fork, commercial model or release date.

## 21. Multi-repository workspaces (W-series)

Owner direction (2026-11-27): nostd evolves from `Workspace → Repository → Agent sessions` to `Workspace → Multiple repositories → Independent and coordinated agent sessions`. The Editor/Agents/Ops switcher in the top bar is a **Mode**, not a workspace (`MODE-01`).

### Terminology and model

- **Workspace**: a named, persistent group of repositories (for example "PULSE Engineering": `pulse-api`, `pulse-web`, `pulse-voice`, `pulse-studio`, `pulse-infrastructure`). Stored in SQLite as `workspace_groups` and `workspace_group_repos` so the existing per-folder `workspaces` table (tabs, dirty buffers, bindings) keeps working unchanged.
- **Repository**: one canonical local folder (today's single-root "workspace" record). It keeps its own Git history, branches, worktrees, environment variables, agent instructions, terminals and deployment configuration.
- **Active repository**: the repository the Editor is focused on. Switching it never terminates agents, dev servers or terminals of other repositories or workspaces.
- **Mode**: Editor, Agents or Ops (`⌘1`–`⌘3`).

### Portable configuration

`.nostd/workspace.json` (version 1): `name`, `repositories[]` (`id`, `name`, relative `path`, `role`, `defaultBranch`, `dependsOn[]`), `orchestration` (`strategy`, `scope`). Credentials, tokens and trusted machine-specific absolute paths stay in local storage only and are never written to this file. Importing a file never trusts a path automatically: every repository path is canonicalized and confirmed by the user, and traversal outside the chosen parent is rejected.

### Capability per module

| Module | Multi-repository capability |
|---|---|
| Editor | Multi-root file explorer and search |
| Agents | Repository-scoped or workspace-scoped sessions |
| Orchestration | Cross-repository task delegation |
| Code Review | Individual and cross-repository review |
| Git | Independent branches and worktrees |
| GitHub | Aggregated PRs, issues and workflow runs |
| Terminal | Repository-specific working directories |
| LSP | Language servers per project root |
| Ops | Multiple environments and server bindings |
| CI/CD | Dependency-aware deployment sequencing |
| Resource Manager | CPU and memory usage per repository |
| Context Engine | Shared and repository-specific context |
| Settings | Workspace defaults with repository overrides |

### Dependency graph (W7)

Each repository of a workspace stores `role`, `defaultBranch` and `dependsOn` (ids of repositories in the same workspace) locally in SQLite. Self-dependencies, cross-workspace ids and cycles are rejected. `workspace_group_dependency_order` returns a dependencies-first `order` and parallel `layers` (stable by workspace position) that orchestration (W8) and release sequencing (W11) reuse.

### Orchestration (W8/W9)

A workspace orchestrator plans a cross-repository task, delegates one agent per repository (each in its own worktree, W6), runs per-repository validation, then a cross-repository integration and review step, and finally opens coordinated pull requests. It must understand repository dependencies (W7), API contracts, shared types and implementation order. Delegation only uses provider-supported capabilities; every agent keeps the existing approval model (no auto-approve, no silent API fallback), and publishing PRs still needs explicit human approval per repository.

W8 slice (implemented): a "Workspace task" in Agents mode takes one task, the repositories to involve and a provider/profile, shows the plan as dependency steps, and only on explicit confirm starts one isolated-worktree session per repository with a preamble (repository, role, dependencies, dependents). A step starts when every session of earlier steps has finished its turn, or when the user chooses "Continue anyway"; a failure holds later steps. Orchestrations (redacted task, provider, profile, per-repository layer/status/session id, released step) persist in SQLite (migration v10) and are removed with their workspace. Per-repository validation, the integration/review step and coordinated PRs remain for W9/W11.

W9 slice (implemented): a workspace task's "Review changes" shows each repository's session worktree change set (uncommitted, working-tree scope, via the read-only `agent_review_diffstat`) grouped in dependency order with per-repository and combined file/+/- totals. Commit and publish stay the existing per-session actions, each with its own approval; there is no batch publish. Per-repository validation reads "no check configured" until repositories can declare a check command. An optional integration review starts one read-only, always-ask session in the focused repository with the combined diffstat to check cross-repository contract consistency.

W10 slice (implemented): the Ops overview gains a workspace section aggregating, per repository of the active workspace, the GitHub repository (saved binding for that folder, else its `origin` remote via the typed, root-validated `repo_github_slug`), open PRs, open issues, failing workflows, recent workflow runs and the server profiles bound to that folder. It reuses the read-only `gh` transport (no new secret storage), degrades per row for repositories without a GitHub remote or without auth, and only loads on workspace change or an explicit Refresh with at most two repositories in flight.

W11 slice (implemented): a coordinated release plan on the Ops overview. Per selected repository the action is either dispatching one of its existing GitHub Actions workflows (ref + environment) or a manual checklist item; steps are layered by the dependency order and a layer stays locked until every earlier step succeeded or was skipped (enforced in Rust). Every dispatch needs a per-step confirmation naming repository, action and target (production also needs explicit approval); the backend resolves the GitHub repository from the registered root, never from the caller, and records the deployment in the audit history. Step status is read back from the workflow run on demand; manual steps are marked done/failed with an optional link. Plans and step state persist in SQLite (migration v11, free text redacted, no secrets) and are removed with their workspace.

W12 slice (implemented): "Export workspace.json" writes `.nostd/workspace.json` into a folder the user picks (paths relative to it, repositories outside it refused by name, portable slug ids instead of local ids, secret-looking values refused). "Import workspace.json" parses strictly (size limit, unknown fields, version, cycles), resolves and canonicalizes each path against the folder holding `.nostd/`, rejects traversal and symlink escapes, and shows each repository as found/missing before creating anything; the backend re-reads the file on confirm. "Save as template" stores the structure only (no paths) in SQLite (migration v12); "New from template" asks the user to locate each repository folder.

### Roadmap

| Phase | Ticket | Scope | Priority |
|---|---|---|---|
| W1 | WS-01 | Persistent workspace registry | P0 |
| W2 | WS-02 | Multiple repository roots | P0 |
| W3 | WS-03 | Workspace switcher and session restoration | P0 |
| W4 | WS-04 | Multi-root explorer, search and Git | P0 |
| W5 | WS-05 | Repository-scoped agent sessions | P0 |
| W6 | WS-06 | Per-repository worktree isolation | P0 |
| W7 | WS-07 | Repository dependency graph | P1 |
| W8 | WS-08 | Cross-repository orchestration | P1 |
| W9 | WS-09 | Cross-repository code review | P1 |
| W10 | WS-10 | Unified Ops and CI/CD dashboard | P1 |
| W11 | WS-11 | Coordinated releases and deployments | P2 |
| W12 | WS-12 | Workspace templates and import/export | P2 |

Exit gates: a workspace with at least two real repositories survives restart with its repositories, active repository and per-repository tabs restored; switching workspaces or repositories leaves running agents, terminals and dev servers alive; no backend command accepts a path outside a registered repository root; `.nostd/workspace.json` never contains credentials or absolute paths.

## 22. Specification and Context Engines (SC series)

Owner direction (2026-11-28): nostd connects specifications, context, planning, tasks, orchestration, validation, review and operations into one auditable lifecycle (Specification → Context → Planning → Task → Orchestration → Validation → Review → Operations). The long-form proposals are [spec-driven.md](spec-driven.md) (SDD) and [context-engineering.md](context-engineering.md) (CE). Both are proposals, not descriptions of the current build.

The SDD-00/CE-00 [audit](architecture/sdd-ce-00-audit.md) maps them against the source and gives the gap matrix. [ADR 0003](adr/0003-spec-and-context-engines-foundation.md) records the shared decisions:
- one Rust scope resolver;
- tasks as the parent of W8 orchestrations;
- review state in SQLite;
- Markdown-first specs in `.nostd/specs/`;
- a read-only, optional Spec Kit adapter;
- a separate opt-in `context.db` FTS5 index;
- one strategy enum, plus a separate workflow mode where Direct is the default and unchanged.

### Roadmap

The SC series merges both specification roadmaps. The full acceptance criteria are in audit §4.

| Phase | Covers | Scope | Priority |
|---|---|---|---|
| SC-00 | SDD-00, CE-00 | Audit, gap matrix, ADR 0003, roadmap integration | P0 |
| SC-01 | CE-01 | Shared `RepoScope` resolver | P0 |
| SC-02 | SDD-04 (part), SDD-006, SDD-013 | Persistent tasks, dependencies, runs and checkpoints, restart reconciliation, Tasks list | P0 |
| SC-03 | SDD-010, CE-08 prerequisite | Review runs, findings and approvals in SQLite | P0 |
| SC-04 | SDD-001/002/003/014, SDD-013 | Native spec artifacts, revisions, REQ/AC parsing, Specs view | P0 |
| SC-05 | SDD-02 | Read-only Spec Kit discovery and import preview | P0 |
| SC-06 | SDD-05 | Plans, revision-bound approvals, workflow modes, gates, persisted stages | P0 |
| SC-07 | CE-02 | Opt-in FTS5 index | P0 |
| SC-08 | CE-03 (symbols deferred), CE-05, CE-06 | Deterministic retrieval, budget, guard, package preview in inspector | P0 |
| SC-09 | SDD-06 | Stage context packages for tasks | P0 |
| SC-10 | SDD-07 | Evidence, validation commands, requirement coverage | P1 |
| SC-11 | SDD-08, CE-08 | Requirement-aware review, remediation bounds, drift | P1 |
| SC-12 | SDD-011, SDD-09, CE-04 (declared edges; inferred graph deferred) | Spec-driven multi-repository execution and cross-repo retrieval | P1 |
| SC-13 | SDD-10 | Optional Spec Kit write and command integration | P1 |
| SC-14 | CE-07 | Approved engineering memory and checkpoints | P1 |
| SC-15 | CE-09 | Context CLI and stdio MCP | P1 |
| SC-16 | SDD-11, SDD-016 | Ops links and UI polish | P2 |
| SC-17 | SDD-12, CE-10 | Benchmarks and hardening | P2 |
| SC-18 | CE-11 | Optional local semantic retrieval | P2 |

SC-18 optional semantic retrieval: deferred — not built; revisit only if SC-17 shows lexical retrieval falls short (CE §6).

Exit gates:
- Direct mode and every W-series workflow behave exactly as before.
- No SDD task starts before its required approvals.
- A requirement is never marked verified without current evidence.
- No context or spec content leaves the machine without an explicit user action.
- No backend command accepts a path or repository outside the resolved `RepoScope`.
- Native SDD works without Spec Kit installed.
