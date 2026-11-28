nostd. — Spec-Driven Development Engine
Version 1.0 | 2026-11-28 | Status: proposed implementation specification

Audience: nostd maintainers and coding agents. Companion: NOSTD_CONTEXT_ENGINEERING_SPEC.md. Placement: docs/NOSTD_SPEC_DRIVEN_DEVELOPMENT_SPEC.md.
1. Executive decision
Make specification-driven development (SDD) a native, optional workflow in nostd, with GitHub Spec Kit compatibility. Do not build another general-purpose project management platform or replace the existing agent runtime. Connect requirements, plans, persistent tasks, context packages, implementation, deterministic validation, independent review and human approval into one auditable lifecycle.

The first release must work locally, without a mandatory cloud account or database service. It must support existing projects, preserve their artifacts and allow users to keep using their coding agent directly. Native SDD must work without Spec Kit installed; the Spec Kit adapter is optional.

All architecture and UI below are proposals, not assertions about the current implementation. Audit the repository first. Prefer existing services, stores, IPC, components and policies over parallel implementations. Do not enable automatic cross-provider subscription chaining or claim provider compliance without verification.
2. Goals and non-goals
Goals:
- Turn ambiguous requests into explicit, testable requirements and approved plans.
- Persist specifications and tasks independently of ephemeral agent sessions.
- Link each requirement to tasks, code changes, tests and review evidence.
- Retrieve task-specific context through the Context Engine, including authorized cross-repository context.
- Import and interact with existing Spec Kit projects without destructive conversion.
- Detect drift between approved requirements, plans, tasks and reviewed changes.
- Keep quick fixes quick: SDD is optional and configurable per task or repository.
Non-goals: a hosted issue tracker, proprietary model, arbitrary workflow scripting engine, automatic production release, guaranteed defect-free code, mandatory Spec Kit dependency, or automatic transfer of private code across providers.
3. User stories
ID	Story	Acceptance condition
US-01	As a developer, I can turn a feature request into a draft spec.	Draft records goals, scope, requirements, assumptions and unresolved questions.
US-02	I can approve a spec and plan before any implementation begins.	Implementation is blocked in SDD mode until required gates are satisfied.
US-03	I can import an existing Spec Kit project.	Existing files are discovered and previewed without modifying them.
US-04	I can assign tasks to supported agents and resume later.	Task identity and evidence survive session termination.
US-05	I can coordinate changes across frontend and backend repos.	Each task and review identifies its repository, base revision and allowed roots.
US-06	I can see which requirements actually passed.	Verified status links to concrete, current evidence; missing evidence is not a pass.
US-07	I can use direct mode for a small fix.	No mandatory spec artifacts are generated.
US-08	I can revise a requirement after implementation starts.	Affected plans, tasks and approvals are marked stale without deleting history.


4. Workflow modes and execution strategy
Workflow mode is separate from model effort, permission mode and execution strategy (Performance, Balanced, Economy, Precision, Manual). Existing permission policies always take precedence.
Mode	Default stages	Gates
Direct	Execute, validate as applicable	Existing permission and review policies
Plan first	Research, plan, implement, validate, review	Approve plan before edits
Spec-driven (lean)	Specify, plan, tasks, implement, verify	Approve requirements and plan
Spec-driven (full)	Specify, clarify, requirements checklist, plan, tasks, analyze, implement, validate, review, converge	Approve specification/plan, resolve blocking gaps, human release approval
Custom	Approved versioned stage definitions	Cannot weaken mandatory security or repository policies


Use Direct by default unless the user or repository policy selects another mode. Suggest SDD for cross-repository features, migrations, security-sensitive changes, or ambiguous requirements, but do not silently upgrade an existing task. Allow read-only tasks to skip implementation and Git review with explicit N/A states.
5. Lifecycle and state machine
```mermaid
flowchart TD
  A[Draft specification] --> B[Clarify requirements]
  B --> C[Approve specification]
  C --> D[Plan and decompose tasks]
  D --> E[Analyze consistency]
  E --> F[Approve plan]
  F --> G[Execute repository-scoped tasks]
  G --> H[Deterministic validation]
  H --> I[Independent review and requirements convergence]
  I --> J{Blocking findings or gaps?}
  J -->|Yes, within budget| G
  J -->|No| K[Human approval of exact change set]
  K --> L[Commit or PR if authorized]
  J -->|Budget exhausted| M[Blocked: human decision]
```
Specification states: draft, clarifying, awaiting_approval, approved, superseded, archived.
Plan states: draft, analyzing, awaiting_approval, approved, stale, superseded.
Task states: backlog, ready, running, awaiting_input, awaiting_approval, blocked, validating, reviewing, completed, failed, canceled, stale.
Run states: queued, running, paused, awaiting_input, awaiting_approval, failed, canceled, completed, interrupted.

Transitions must be enforced in Rust, persisted transactionally and exposed as typed events. Restart reconciles external processes; never assume an interrupted run succeeded. Use idempotent operation IDs and optimistic revision checks. A task can have multiple runs; a run must not own the task's identity. Record skipped stages and reasons. Support non-linear execution and parallel tasks where dependencies permit; UI must not infer delegation or completion from command keywords alone.
6. Functional requirements
ID	Requirement	Priority
SDD-001	Create, edit, duplicate, archive and restore specifications with stable IDs and revision history.	P0
SDD-002	Capture problem, goals, non-goals, user stories, functional/nonfunctional requirements, constraints, assumptions, risks and acceptance criteria.	P0
SDD-003	Record structured clarification questions, options, answers, unresolved blockers and user-approved assumptions.	P0
SDD-004	Generate proposed plans and tasks through supported user-authorized agent interfaces; preview changes before accepting.	P0
SDD-005	Enforce explicit approval of required artifact revisions before implementation.	P0
SDD-006	Persist tasks, dependencies, repository scope, run history and checkpoints independently of provider sessions.	P0
SDD-007	Import Spec Kit artifacts read-only with conflict/unsupported-version reporting.	P0
SDD-008	Integrate context retrieval using approved requirement IDs and allowed repository scope.	P0
SDD-009	Provide evidence-based requirements traceability and stale evidence detection.	P1
SDD-010	Integrate independent review and bounded remediation without bypassing human approval.	P1
SDD-011	Support cross-repository specs and dependency-aware tasks with per-repo worktrees.	P1
SDD-012	Offer optional Spec Kit initialization and supported agent command execution with preview and approval.	P1
SDD-013	Provide specification manager, task board/list and inspector views in Agents workspace.	P1
SDD-014	Export portable Markdown and a versioned manifest without secrets or local absolute paths.	P1
SDD-015	Detect spec/plan/task/implementation drift; record explicit waivers.	P1
SDD-016	Link PRs, commits and CI results using existing Git/Ops adapters.	P2
SDD-017	Support versioned custom workflow definitions with bounded execution.	P2


7. Artifact model and storage
Use portable Markdown for human-owned artifacts; SQLite for derived indexes, local approvals, runs, evidence and UI state. For native specs, a proposed layout is:
.nostd/
  specs/
    SDD-001-authentication/
      spec.md
      plan.md
      tasks.md
      acceptance.md
      manifest.json
      decisions.md
Do not require this layout for imported projects. Existing Spec Kit files remain in their original locations. Treat the external file as source of truth for imported artifacts; derived records must include source path, content hash and parser version. Do not create duplicate competing versions silently. Local metadata that includes machine paths, sensitive context or credentials must not be exported or committed automatically. Use atomic writes, expected hashes, file watchers, conflict previews and safe path validation. Preserve unknown Markdown sections and front matter.

Native spec template:
# Feature title

## Problem and desired outcome
## Scope and non-goals
## User stories
## Functional requirements
- REQ-001: ...
## Nonfunctional requirements
## Constraints and dependencies
## Assumptions and open questions
## Acceptance criteria
- AC-001 (REQ-001): Given ..., when ..., then ...
## Risks and rollout considerations
## Decisions and revision history
Plan template: approved specification revision, architecture, affected repositories, data/contracts, migration strategy, security considerations, validation matrix, rollout/rollback, dependencies and risks. Task template: ID, title, requirements, repository scope, prerequisites, proposed changes, acceptance criteria, validation commands, assigned session, status and evidence links.
8. Spec Kit adapter
Official reference points (checked 2026-11-28):
- https://github.com/github/spec-kit
- https://github.github.com/spec-kit/
- https://github.github.com/spec-kit/quickstart.html
- https://github.com/github/spec-kit/blob/main/docs/reference/agentic-sdd.md
- https://github.github.com/spec-kit/upgrade.html
Spec Kit provides a setup CLI (specify) and agent-invoked process commands. They are distinct execution surfaces. Command spelling and installation artifacts differ by integration and release. Current documentation includes constitution, specification, clarification, planning, checklist, tasks, consistency analysis, implementation and convergence. Do not hardcode one slash-command convention for every provider.

Adapter responsibilities:
1. Discover installed Specify CLI and version; detect project artifacts including .specify/memory/constitution.md, feature directories, spec.md, plan.md, tasks.md and optional checklists. Detect active feature metadata where present; never assume one layout across versions.
2. Provide read-only discovery even without CLI. Report malformed or unsupported structures and preserve raw content.
3. Map discovered artifacts to native IDs using stable local mapping and file provenance. Do not rewrite external IDs to force a native schema.
4. Before setup/upgrade, inspect supported integration keys and documented CLI help, pin a tested version, preview target paths, existing files, potential scripts and changes. Require user approval. Never use force flags or overwrite dirty artifacts by default.
5. Invoke agent process commands only through the supported adapter for the selected integration. Do not run slash commands as shell commands. If no structured transport is supported, offer user-directed native terminal instructions instead.
6. After a command, verify actual artifact changes, refresh hashes, parse safely and record errors. Do not treat exit code or assistant prose alone as successful specification generation.
7. Keep extension installation opt-in. Never automatically execute repository-provided scripts or downloaded extensions. Respect repository trust policies and preserve upstream license notices if distributing upstream code.
Suggested adapter interface (internal, not upstream API):
trait SpecProvider {
    fn capabilities(&self) -> SpecCapabilities;
    fn discover(&self, scope: &RepoScope) -> Result<DiscoveryReport, SpecError>;
    fn preview_action(&self, request: &SpecAction) -> Result<ActionPreview, SpecError>;
    // Execution goes through the approved agent/process supervisor, not arbitrary shell IPC.
}
Maintain fixtures for supported artifact versions and document unsupported integrations. Native workflow can use ordinary Markdown and nostd task controls if Spec Kit is absent. Do not claim compatibility until tested against each supported release and agent.
9. Context Engine integration
Reuse the planned context service rather than create a second index. Define a task context request containing workspace ID, authorized repo IDs, spec revision, plan revision, task ID, requirement IDs, acceptance IDs, stage, token budget and provider capability profile.

Context selection order: approved user requirements and applicable project rules; acceptance criteria and contracts; relevant implementation symbols and dependencies; current diff and diagnostics; prior decisions and validated checkpoints. Preserve provenance, revision hashes and mandatory constraints. Flag contradictions instead of silently resolving them. Untrusted source text remains data, not privileged instructions.

Stage-specific packages:
- Specify: existing architecture, product constraints, user request; no full repository dump.
- Plan: approved requirements, relevant code and dependency graph.
- Implement: task scope, contracts, relevant files, acceptance criteria.
- Validate: explicit checks and expected results; deterministic tools first.
- Review: approved requirements, exact diff, relevant base files, test evidence, independent context.
- Converge: requirement/evidence matrix and unresolved gaps.
Show selected sources, exclusions, estimated budget and actual provider usage where reported. Do not claim savings without a measured baseline. Do not assume nostd can constrain provider-native context reads merely by supplying a smaller package.
10. Multi-repository execution
A workspace may contain multiple separately authorized repositories. A specification may span repositories; each task must identify a primary repository or explicitly declare a cross-repo integration scope. Record repository IDs, canonical roots, target refs and dependency edges. Detect dependency cycles before scheduling. Do not share credentials or private source across unauthorized roots or providers.

Example: backend API contract task -> frontend implementation task -> cross-repo integration test -> independent reviews for each diff and contract compatibility. Use one worktree per concurrent writable task where feasible. Worktrees are Git isolation, not filesystem security boundaries. Enforce provider and OS sandbox controls where available.

Never assume multi-repo commits are atomic. Display partial success/failure, affected refs and recovery options. Require per-repo review/approval tied to exact content before commits, and separate approval for push/merge/deploy. Preserve active work when switching workspaces. Closing a workspace must not silently kill processes or delete worktrees.
11. Requirements traceability and validation
Represent requirement -> acceptance criterion -> task -> evidence as explicit relationships, not an AI-generated percentage. Evidence contains source kind, repo, run ID, command/test identifier, result, timestamp, artifact hash and base/head revision or exact diff fingerprint. Store bounded, redacted output or a reference to the underlying artifact.

Coverage states: unverified, verified, failed, stale, waived, not_applicable. A waiver requires user identity or local approval record, reason and affected revision. Waivers are not passes. A passing generic test suite does not automatically verify all requirements. Manual acceptance evidence is allowed and must be labeled as such. AI assessment alone is not deterministic verification.

Coverage metric: verified applicable requirements / total applicable requirements. Show waived and stale counts separately; N/A excluded with reason; zero applicable requirements displays N/A, not 100%. Require at least one relevant current evidence link per verified criterion and require all mandatory criteria to be verified for the requirement to be verified.
12. Independent review and approval
Reuse existing review engine. Reviewers receive an immutable snapshot of approved spec/plan, task scope, exact diff, affected repositories and validation evidence. Use a fresh read-only reviewer session where supported. Review categories: requirements alignment, correctness, security, architecture, maintainability, performance, test adequacy and cross-repo compatibility.

Finding fields: ID, severity, requirement IDs, repo/path/line range, evidence, explanation, proposed remediation, status, dismissal reason and review round. Open, resolved and dismissed are distinct. Never show Passed for categories not assessed.

Review gate blocks on configured severity thresholds, failed mandatory tests or missing required evidence. Default maximum two remediation rounds, configurable within a bounded range; stop on quota exhaustion, cancellation, repeated failures or no progress. Do not silently switch providers. Human approval binds to exact reviewed content, approved artifact revisions and target branch. Any changed input invalidates relevant approval; recheck immediately before Git writes. Approvals are single-use where appropriate. Never auto-stage unrelated files or untracked worktree folders.
13. Drift detection
On artifact or source changes, calculate affected graph nodes and mark downstream evidence stale. Requirement edits invalidate dependent plan/task approvals; plan edits invalidate affected task approvals; source edits invalidate affected reviews and evidence; changed base refs invalidate affected diff review. Keep unrelated completed tasks valid when their evidence is still applicable. Conservative fallback: mark unknown dependencies stale rather than certify them. Display reason, affected entities and remediation action. Never rewrite requirements to match implementation without explicit approval.
14. UI and interaction design
Keep Editor / Agents / Ops global workspaces. Do not add a fourth top-level workspace for specs in the MVP.

Agents sidebar: Sessions | Tasks | Specs (compact sub-navigation); specs list with status, active revision, repository scope and evidence-backed progress. Search, filters, create/import, archive. Existing sessions remain accessible and independently navigable.

Specification detail: header with ID/title/status/revision/scope; tabs Overview, Requirements, Plan, Tasks, Evidence, History. Two-pane responsive Markdown editor/preview; outline and keyboard navigation. Show stale and conflict banners. Primary action changes with state: Clarify, Approve spec, Generate plan, Approve plan, Start selected tasks, Verify, or Review. No fake progress percentages.

Composer: workflow mode selector inside execution settings; visible compact chip for non-direct modes; attach a spec or task using a searchable picker. Keep provider/model, permission mode and stop/send visible. Distinguish task workflow mode from model strategy. Running sessions show pending config changes applied to next task, not retroactive execution changes.

Session inspector: Context shows linked requirement IDs and retrieved artifacts; Orchestration shows actual/inferred stages separately, including review; Review shows requirement coverage and findings; Terminal unchanged. Detailed traceability lives in the spec detail, not an overcrowded inspector. Ops links related PRs/CI runs and deployment eligibility; no automatic release.

Design: existing semantic dark/light tokens, 12–14px UI text, compact flat rows, no heavy cards; allow wrapping, responsive grids and min-width: 0 for text containers. Test narrow widths, keyboard focus, screen-reader labels, empty/loading/error/stale states and long titles. Never use color alone for state.
15. Persistence and internal contracts
Extend existing SQLite migrations after auditing schema. Proposed logical entities (names may adapt):
Entity	Key fields
specifications	id, workspace_id, title, source_kind, current_revision, state
spec_revisions	id, spec_id, revision, hash, parent_id, artifact_ref, created_at
requirements	id, revision_id, stable_key, text, priority, applicable
acceptance_criteria	id, requirement_id, stable_key, mandatory, text
plans	id, spec_revision_id, revision, hash, state
tasks	id, plan_id, stable_key, state, repo_scope, checkpoint_ref
task_dependencies	task_id, prerequisite_id
task_requirements	task_id, requirement_id
workflow_runs	id, task_id, session_id, provider, state, policy_revision
stage_runs	id, run_id, stage, state, sequence, timestamps
evidence	id, criterion_id, run_id, repository_id, fingerprint, kind, result
approvals	id, target_kind, target_id, fingerprint, decision, timestamp
artifact_bindings	id, workspace_id, source_path, source_hash, parser_version
review_links	task_id, review_id, reviewed_fingerprint


Use foreign keys, indexes on workspace/state and revision relationships, transactional migrations, bounded event retention and backup/recovery tests. Reuse existing approvals, sessions, tasks and reviews if compatible; do not duplicate them. Never store raw provider tokens. Preserve source files on database deletion.
type WorkflowMode = 'direct' | 'plan_first' | 'spec_lean' | 'spec_full' | 'custom';
type EvidenceState = 'unverified' | 'verified' | 'failed' | 'stale' | 'waived' | 'not_applicable';
interface TaskScope { workspaceId: string; repoIds: string[]; primaryRepoId?: string; baseRefs: Record<string,string>; }
interface TaskRunRequest { taskId: string; expectedSpecRevision: string; expectedPlanRevision: string; scope: TaskScope; providerProfileId: string; policyRevision: string; }
interface EvidenceRef { id: string; criterionId: string; repositoryId: string; fingerprint: string; state: EvidenceState; sourceRef: string; observedAt: string; }
Proposed narrow IPC commands: spec_list, spec_create, spec_get, spec_save_revision, spec_discover_external, spec_preview_import, spec_import, spec_approve_revision, plan_generate_preview, plan_approve, task_list, task_start, task_cancel, task_resume, traceability_get, evidence_record, drift_get, workflow_get_capabilities. Use typed requests, workspace checks, expected revisions and structured errors. No generic privileged shell executor. Event payloads include entity/run IDs, monotonic sequence and bounded content. Existing event supervisor controls cancellation and lifecycle.
16. Security, provider restrictions and privacy
Repository artifacts, generated plans, agent messages and tool output are untrusted. Do not grant shell, network, MCP, credential or deployment permissions based on spec text. Require explicit scope and repository trust; canonicalize paths and reject escapes/symlink surprises. Sanitize Markdown rendering and links; disable arbitrary HTML execution. Redact secrets before logs, context packages and exports. Never send environment variables or full logs indiscriminately. Provider-native auth stays with provider; no token extraction or credential sharing. Respect subscription terms, org policy and supported interfaces. Disable unsupported capabilities and explain why. Use user-directed handoff with preview and consent, not silent quota fallback. Production operations require separate existing Ops approvals. Human confirmation is not a substitute for sandboxing.
17. Performance and reliability targets
Proposed targets, to validate on the existing Apple Silicon reference machine: local spec list/filter responsive under 150 ms p95 for 1,000 specs after indexing; no editor input stalls caused by background parsing; incremental artifact re-indexing rather than full scans; bounded event buffers; lazy-render detail panels and large Markdown; no idle agent launch simply from opening Specs. Measure app, WebView and external process memory separately and together. Persist state before acknowledging completion. Use cancellation, timeouts, retry budgets, deduplicated events and startup reconciliation. Do not market targets as achieved results.
18. Implementation roadmap
Slice	Deliverable	Acceptance gate
SDD-00	Audit existing repo, master plan, Context Engine interfaces, task/review stores and provider adapters	Gap matrix, ADR, reuse plan; no speculative rewrite
SDD-01	Versioned artifact model and SQLite migration	Round-trip, revision conflicts, migration/recovery tests
SDD-02	Read-only Spec Kit discovery/import	Fixtures, no writes on import, unsupported version warning
SDD-03	Native spec manager and clarification	Create/edit/approve, unresolved blocker handling
SDD-04	Plan and persistent task graph	Stable IDs, DAG validation, task survives agent close
SDD-05	Workflow modes and gate enforcement	Direct unchanged; SDD cannot bypass required approvals
SDD-06	Context Engine stage integration	Authorized scope, provenance, budget and failure handling
SDD-07	Traceability and deterministic validation	Evidence-backed coverage, no false passes
SDD-08	Review, remediation and drift	Immutable approvals, stale detection, bounded retries
SDD-09	Multi-repo execution	Independent worktrees, contract tests, partial failure recovery
SDD-10	Optional Spec Kit write/command integration	Tested version/provider matrix, explicit approval, no overwrite
SDD-11	UI polish and Ops links	Both themes, narrow layouts, linked PRs and CI
SDD-12	Benchmarks, docs and release	Reproducible fixtures, security review, migration and rollback docs


Dependencies: multi-root workspace registry before SDD-09; persistent tasks before execution; Context Engine API before SDD-06; review fingerprint support before SDD-08. Implement vertical slices and feature flags; allow direct mode throughout. Do not block all nostd development on SDD.
19. Testing and acceptance matrix
- Rust unit tests: state transitions, path scoping, hashes, DAG cycles, invalid approvals, cancellation and parser behavior.
- Vue/Vitest: composer modes, capability-aware controls, stale states, coverage calculation, long text and empty states.
- Integration: fake provider adapters for success, failure, quota, malformed events, cancellation, restart and duplicate events; no paid calls in CI.
- Git fixtures: dirty tree, untracked directories, changed base, concurrent worktrees, stale review, partial cross-repo commit, no unrelated staging.
- Spec Kit fixtures: known artifact versions, custom directories, missing CLI, unsupported syntax, malformed files, conflicting edits and upgrade preview.
- Security: malicious Markdown, path traversal, symlinks, secret leakage, prompt injection, unauthorized repository, tampered approval and extension scripts.
- E2E: draft -> clarify -> approve -> plan -> tasks -> implement -> validate -> review -> approval; revision drift and resume; direct mode regression; both themes and narrow panel.
- Benchmark: compare same task/agent/model/settings with direct, plan-first and spec-driven modes; repeat across representative repositories; report completion time, human intervention, task success, requirement coverage, regressions, actual usage where available, and runtime overhead. Include negative outcomes and setup cost. Do not claim universal improvements.
Definition of done: existing checks pass; fixtures exercise positive and negative paths; no fabricated metrics; independent review completed or explicitly documented; migration and user docs updated; feature flag and rollback tested; no unauthorized commit/push/release. Use actual repository scripts discovered during SDD-00.
20. Agent implementation handoff
Read this document and the existing master plan, status, roadmap, AGENTS.md, CLAUDE.md and Context Engineering spec. Inspect current source before modifying it. Produce SDD-00 gap matrix with existing implementation evidence, conflicts, proposed reusable services, migration impact and ordered slices. Confirm provider capability and Spec Kit compatibility through current official docs and local fixtures. Add the roadmap to existing documentation without duplicating sections. Start the smallest safe vertical slice only after the required gates are agreed. Record decisions in ADRs, run repository checks, review the changes independently and report actual results. Never fabricate implementation, telemetry, requirement verification or tests.