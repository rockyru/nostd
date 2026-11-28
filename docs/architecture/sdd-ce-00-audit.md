# SDD-00 / CE-00 — Repository audit, gap matrix and integrated plan

**Status:** Audit result (2026-11-28) · **Inputs:** [spec-driven.md](../spec-driven.md) (SDD), [context-engineering.md](../context-engineering.md) (CE), [MASTER_PLAN.md](../MASTER_PLAN.md) §21, [STATUS.md](../STATUS.md), source at `main` `9bda9ca`. **Decisions:** [ADR 0003](../adr/0003-spec-and-context-engines-foundation.md).

This document records what the code does **today** and what the two proposals still need. It does not change any code. Every "Exists" row cites source; nothing here is a test result, benchmark or provider capability claim. Line numbers are as of `9bda9ca` and will drift.

Legend: **Exists** (meets the need, reuse as is) · **Partial** (reuse, extend) · **Missing** · **Unsupported** (intentionally not built / not permitted).

## 1. Current foundation (evidence)

| Area | State | Evidence |
|---|---|---|
| Multi-repository workspace registry | Exists | SQLite v8 `workspace_groups`, `workspace_group_repos` (`src-tauri/src/storage/mod.rs` ~2064); repositories are `workspaces` rows with TEXT ids. W1–W12 implemented (MASTER_PLAN §21). |
| Repository dependency graph + cycle detection | Exists | `workspace/dependency_graph.rs` `dependency_order` (layers, `find_cycle`), v9 `workspace_group_repo_deps`. |
| Per-call repository scope check | Partial | `grouped_repo_root` (`commands/mod.rs` ~538, `storage::grouped_repo_path` ~732) resolves a repo only if **some** workspace contains it and the folder still canonicalizes; it does not check membership of a *specific* workspace, and `agent_repo_roots` (~552) unions repositories of every group. `git::allowed_agent_dir` (`git/mod.rs` ~425) accepts the root or a registered linked worktree. |
| Editor root | Partial | `WorkspaceService.root` is a single focused root (`workspace/mod.rs` ~90); other repos go through `grouped_repo_root`. Adequate; no change needed for SDD/CE. |
| Migrations | Exists | Hand-written `apply_migrations`, one transaction, `schema_migrations` v1–v12, 19 tables, single `Mutex<Connection>` with WAL + FKs (`storage/mod.rs` ~339, ~380, ~1782). |
| Agent sessions | Exists | `SessionState` (`agents/protocol.rs` ~31), adapters `acp.rs`, `claude_cli.rs`, `codex_app_server.rs`, `http_provider.rs`; transcripts persisted redacted in `agent_conversations` (v6/v7). Live sessions in memory only. |
| Worktree isolation per session | Exists | `git::create_agent_session_worktree` (`git/mod.rs` ~369), `isolate` flag. |
| Persistent task independent of sessions | **Missing** | Only W8 `workspace_orchestrations` (+ `_repos` with `pending/running/done/failed` and `session_id`). No task table, task-to-task dependencies, plans or runs. |
| Stage / run model | **Missing** | Orchestration tab stages are inferred from timeline tool events (`src/utils/orchestrationGraph.ts`); nothing persisted. |
| Execution strategy / effort | Exists | Performance/Balanced/Economy/Precision/Manual (`src/utils/agentWorkflow.ts`, `agents/workflow.rs`); composer Execution settings dialog. |
| Workflow mode (direct / plan-first / spec) | **Missing** | No concept today. |
| Independent review | Exists | Fresh reviewer session, structured report (`agents/review.rs`), severities, category `passed/findings/notApplicable/notChecked`, repo policy from `nostd.yaml`. |
| Review change-set binding | Exists (content only) | `review_tree_id` (`git write-tree` on a temp index, `git/review.rs` ~274); `git_commit_approved` (`git/review.rs` ~300, behind the `agent_review_commit` command) refuses a changed tree. The binding does not include artifact revisions or the target branch. |
| Review persistence, finding status | Exists (SC-03) | Review runs, findings (`open/resolved/dismissed`) and single-use approvals in SQLite v14 (`storage/review.rs`); legacy `nostd.review.runs` imported once. Before SC-03: localStorage, max 40, dismissals a side list. Auto-fix rounds default to 2, user-adjustable 1–5 (`clampAutoFixRounds`, `MAX_AUTO_FIX_ROUNDS = 5`, `src/utils/codeReview.ts` ~105; default in `stores/review.ts` ~185). |
| Requirements given to reviewer | Partial | Optional free-text `requirements`, taken from the first user message (`review.rs` ~118, `codeReview.ts` ~72). |
| Approval records | Partial | Agent permission decisions are in memory only; Ops actions persist `approved_by_user` (v4, v5); commit approvals persist in `review_approvals` and are consumed by `agent_review_commit` (SC-03). |
| File search | Exists | Allowlisted ripgrep with walk fallback, 500 result cap (`workspace/search.rs`); per repo `repo_search`. |
| File watcher | Exists | `notify` 9 (`workspace/watcher.rs`). |
| Code index (FTS5 / symbols) | Partial (SC-07) | Opt-in FTS5 line-chunk index in `context.db` (`src-tauri/src/context/`); FTS5 in the bundled SQLite confirmed by a runtime test. No Tree-sitter or symbol index. |
| LSP | Partial | Diagnostics, completion, hover for 4 servers (`runtime/lsp.rs`); no symbol/definition/reference requests. |
| Context inspector | Partial | Shows provider context window, usage meters and an Environment section (provider, model, workspace, branch, isolation, session edits) (`AgentDashboard.vue` ~3281–3430); no retrieved context. |
| Attachments + redaction | Exists | Typed, size-limited attachments (`utils/attachments.ts`, `agents/prompt_input.rs`); log sanitizer used by AI diagnostics (phase 7). |
| Typed events | Partial | Named events with typed payloads + `agent_get_session(since_sequence)` polling; no general event supervisor. |
| `.nostd/` portable folder | Exists | `.nostd/workspace.json` (W12), `.nostd/extensions/`; repo config in `nostd.yaml`. |
| Spec artifacts / traceability / Spec Kit | **Missing** | Nothing found for `spec kit`, `.specify`, acceptance, traceability. |
| Git / GitHub / Ops | Exists | Worktrees, approved commit + PR publish, `gh` transport, W10 aggregation, W11 release plans. |

## 2. Consolidated gap matrix

Each row is one requirement from the specs, mapped to its current state, what is reused, and the integrated slice (§4) that closes it.

### 2.1 Workspace and scope (CE-01, SDD §10)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Workspace → repositories with stable ids | Exists | `workspace_groups`, `workspaces.id` | — |
| Repository dependency edges, cycle rejection | Exists | `dependency_graph.rs` | — |
| Single-root records migrate without losing history | Exists | W1–W3 kept `workspaces` rows | — |
| One typed scope object (workspace, repo ids, primary repo, base refs) validated in Rust, including membership of the *given* workspace | Exists | `workspace::scope::resolve_scope` (SC-01) over `group_member_repo` + `verify_registered_root`; `ResolvedScope::repo_for_dir` over `allowed_agent_dir` | SC-01 |
| Worktree identity distinct from repository | Partial | `git_worktrees`, `repo_worktrees` | SC-01 |
| Cross-repo scope requires explicit user selection | Partial | W5 "Run in", W8 repo picker | SC-01 |

### 2.2 Persistent tasks and orchestration (SDD-004/006/011, SDD §5)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Task entity survives session close and restart | Exists (SC-02) | — | SC-02 |
| Task dependencies, DAG validation | Exists (SC-02) | cycle algorithm in `dependency_graph.rs` (generalise over string node ids) | SC-02 |
| Multiple runs per task, run ≠ task identity | Exists (SC-02) | `agent_conversations` (link by session id) | SC-02 |
| Task checkpoints (SDD-006: base/head revision per run) | Partial (SC-02: base/head commit per run) | `review_tree_id`, `git_worktrees` | SC-02 (`checkpoint_ref`); richer CE-07 checkpoints in SC-14 |
| Restart reconciliation (`running` → `interrupted`) | Exists (SC-02, task runs) | frontend marks stale W8 sessions failed (`stores/workspaceTasks.ts`) | SC-02 |
| Transitions enforced in Rust, optimistic revision | Exists (SC-02) | migration/transaction pattern | SC-02 |
| Cross-repo delegation per repository worktree | Exists (W8; task-linked since SC-12) | `workspace_orchestrations.task_id`, `workspace_orchestration_repos.task_run_id` | SC-12 |
| Persisted stages, actual vs inferred shown separately | Exists (SC-06 `stage_runs`) | inferred graph (`orchestrationGraph.ts`) | SC-06 |
| Workflow modes and gates (Direct unchanged) | Exists (SC-06) | Execution settings dialog | SC-06 |

### 2.3 Specifications (SDD-001/002/003/005/014)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Spec create/edit/archive with stable ids and revisions | Exists (SC-04; duplicate later) | atomic write (`workspace` service) | SC-04 |
| Markdown artifacts in `.nostd/specs/`, SQLite derived index | Exists (SC-04) | `.nostd/` convention (W12) | SC-04 |
| REQ / AC extraction, unknown sections preserved | Exists (SC-04) | — | SC-04 |
| Clarifications, blockers, approved assumptions | Exists (SC-04 records, SC-06 spec_full gate) | — | SC-04 (records), SC-06 (gates) |
| Approval bound to revision hash | Exists (SC-06 `approvals`) | review `tree_id` binding pattern | SC-06 |
| Portable export without secrets / absolute paths | Exists (SC-04) | W12 export rules and secret refusal | SC-04 |
| SDD-013 views: Specs list/detail, task list, inspector links | Missing | Agents sidebar, inspector tabs | SC-02 (tasks), SC-04 (specs), SC-16 (board, polish) |
| Spec list responsive at 1,000 specs (proposed 150 ms p95, unmeasured) | Missing | — | SC-04 builds it, SC-17 measures it |

### 2.4 Spec Kit adapter (SDD-007/012, SDD §8)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Read-only discovery without the CLI | Exists (SC-05) | path canonicalisation helpers | SC-05 |
| Detect `specify` CLI version | Exists (SC-05, `--version` only) | allowlisted binary resolution (`platform.rs`) | SC-05 |
| Map external ids by provenance, never rewrite | Exists (SC-05, configurable patterns) | `artifact_bindings` (SC-04) | SC-05 |
| Setup / upgrade / agent commands with preview | Exists (SC-13) | approval UI patterns | SC-13 (P1) |
| Extensions / repository scripts never auto-run | Unsupported by design | — | — |

### 2.5 Context engine (CE-02…CE-06, SDD-008)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Incremental index, ignore rules, deny list | Exists (SC-07) | `rg --files` (else `git ls-files`) ignore handling, mandatory deny list, per-root `notify` watcher | SC-07 |
| SQLite FTS5 chunks | Exists (SC-07) | bundled SQLite FTS5 (runtime-tested), contentless table over `context_chunks` | SC-07 |
| Symbols / graph (Tree-sitter, LSP references) — CE-03 symbol queries and the graph half of CE-04, P0 in CE | Missing | LSP client | **Deferred** by ADR 0003 §6 (deviation from CE priorities, needs owner approval); revisit after SC-07 evaluation |
| Evaluation fixtures from the first index slice (CE §15) | Exists (SC-07) | `src-tauri/tests/fixtures/context/` (synthetic repo + labelled queries) | SC-07 |
| Deterministic retrieval with reason codes (lexical, path, changed file, diagnostics) | Exists (SC-08) | FTS5 index, `git_status`/`git_review_diff`, LSP diagnostics already held by running sessions; RRF k=60 | SC-08 |
| Budget, guard (secret filtering), digest | Exists (SC-08) | attachment + log sanitizers (`contains_likely_secret`), deny list re-applied, re-read + hash check | SC-08 |
| Strategy-driven budgets | Exists (SC-08) | existing strategy enum (no second enum); tunable defaults | SC-08 |
| Inspector Context section with evidence | Exists (SC-08) | Context tab "nostd context package" section, composer text attachment | SC-08 |
| Stage-specific packages from requirement ids | Exists (SC-09) | SC-08 retrieval + `task_requirements` links, `task_context_build` | SC-09 |
| Cross-repo retrieval within explicit scope | Exists (SC-12, declared edges only) | `declared_expansion`, reason `declared_dependency` | SC-12 |

### 2.6 Traceability, review, drift (SDD-009/010/015, CE-08)

| Requirement | State | Reuse | Slice |
|---|---|---|---|
| Review runs and findings in SQLite with status | Exists (SC-03) | `ReviewRun` shape, `review.rs` parser | SC-03 |
| Requirement → AC → task → evidence relations | Exists (SC-10) | `task_requirements` (SC-09), `evidence` + `evidence_waivers` (v19) | SC-10 |
| Per-repository validation command | Exists (SC-10) | `nostd.yaml` `validation:` (argv, allowlisted programs); W9 lists them read-only | SC-10 |
| Coverage states, no false passes, N/A ≠ 100% | Exists (SC-10) | pure `compute_coverage`, `traceability_get` | SC-10 |
| Reviewer receives approved requirement ids | Exists (SC-11) | `build_review_request_with`, `ReviewTaskLink` | SC-11 |
| Stale propagation on spec/source/base change | Exists (SC-11) | `specs/drift.rs` `drift_get` | SC-11 |
| Bounded remediation (default 2, configurable within a bound) | Exists | `clampAutoFixRounds` (default 2, range 1–5) | — |
| Approval bound to content + approved artifact revisions + target branch | Exists (SC-11, task-linked reviews) | `review_approvals` v20 columns | SC-11 |

### 2.7 Later (P1/P2)

| Item | State | Slice |
|---|---|---|
| CE-07 engineering memory and checkpoints | Exists (SC-14) | SC-14 |
| CE-09 CLI / MCP | Exists (SC-15: read-only `nostd-context` CLI + stdio MCP; `get_symbol` not built) | SC-15 |
| SDD-016 PR / CI links to specs and tasks | Exists (SC-16: `task_links`, Ops chips, user-clicked CI evidence) | SC-16 |
| SDD-12 slice / CE-10 benchmarks and hardening | Exists (SC-17: `docs/benchmarks/sc17-report.md`, `sc_hardening_tests`) | SC-17 |
| CE-11 semantic retrieval | Deferred (SC-18 not built) | SC-18 |
| CE-12 standalone release / SDD-017 custom workflows | Missing | after SC-18, on demand |

## 3. Reusable components and conflicts resolved

**Reuse, do not duplicate:** workspace registry and `grouped_repo_root` (scope); `dependency_graph.rs` (task DAG); W8 orchestrator (cross-repo execution: tasks link to it, there is no second orchestrator); `review.rs` + `review_tree_id` (review and approval binding); execution strategy enum (context budget presets); `search.rs` + `notify` watcher (indexing input); attachment and log sanitizers (context guard); `.nostd/` and W12 export rules (portable specs); Execution settings dialog (workflow mode); Agents sidebar (Sessions / Tasks / Specs sub-navigation); existing event + `since_sequence` polling (no new event bus).

**Conflicts found and how they are resolved (details in ADR 0003):**

1. *Two strategy concepts.* CE defines Economy/Balanced/Performance/Precision/Manual budgets; nostd already has the same five execution strategies. → One enum; context budget is a property of the existing strategy.
2. *SDD "tasks" vs W8 "workspace task".* → The new `tasks` table is the parent; W8 orchestration rows gain a nullable `task_id`. The W8 UI keeps working.
3. *Review state in localStorage.* SDD needs immutable, queryable approvals and findings. → Move to SQLite first (SC-03) with a one-time import.
4. *Index location.* Bulk FTS writes inside `nostd.db` would share the single `Mutex<Connection>` used by every command (a likely contention risk, not measured). → Separate `context.db` with its own connection on a worker thread, opt-in per repository, deletable as one file.
5. *CE crate layout* (`crates/nostd-context-core`). → Start as `src-tauri/src/context/` with no Tauri types inside the core functions; extract only when CLI/MCP (SC-15) needs it.
6. *ID collision.* SDD's example folder `SDD-001-authentication` reuses the SDD requirement namespace. → Native spec ids are `SPEC-NNN`; requirement and acceptance keys are `REQ-NNN` / `AC-NNN` per spec.
7. *Spec Kit layout unknowns.* Official docs (checked 2026-11-28) confirm `.specify/memory/constitution.md`, `.specify/feature.json` (active feature; override `SPECIFY_FEATURE_DIRECTORY`), `specs/<feature>/spec.md|plan.md|tasks.md`, `checklists/requirements.md`, MIT license, upgrade never touches `specs/`. They do **not** state task or requirement id syntax. → The parser treats ids as configurable patterns validated by fixtures from a pinned release; until then unknown lines are kept as raw text.
8. *Restart state.* Tasks use `interrupted` for runs found `running` at startup; W8 rows keep `failed` (their CHECK constraint allows only `pending/running/done/failed`) until SC-12 links them to task runs.
9. *Symbol graph priority.* CE marks CE-03/CE-04 P0 including symbols and a dependency graph; this plan defers symbols and inferred graphs until lexical retrieval is measured (needs owner approval). Cross-repo edges use the declared W7 dependencies only.
10. *Approval fingerprint.* The proposal binds approval to content, artifact revisions and target branch; today only the content tree id is bound. → SC-11 extends the fingerprint to `tree_id + spec revision hash + plan revision hash + target ref`.

Remediation bounds already match the proposal: default 2 rounds, configurable 1–5.

## 4. Integrated slice order (SC series)

Order follows the owner's priorities, adjusted for dependencies: shared workspace foundation (scope), persistent tasks, durable review storage (traceability and approvals need it, so it moves early), specification management, context retrieval, traceability, requirement-aware review, then spec-driven multi-repository orchestration (which needs all of the above). Each slice is one PR behind a feature flag where it adds UI, with Rust + Vitest tests, an independent review and the acceptance criteria below. Direct mode stays the default and unchanged throughout.

| Slice | Covers | Deliverable | Acceptance criteria | Depends on |
|---|---|---|---|---|
| SC-00 | SDD-00, CE-00 | This audit, ADR 0003, roadmap integration | Gap matrix cites source; no code changes | — |
| SC-01 | CE-01 remainder | `RepoScope` type + one Rust resolver over `grouped_repo_root` / `allowed_agent_dir` | Rejects unknown workspace/repo id, repo removed from group, moved folder, symlink escape, worktree of another repo; accepts registered worktree | — |
| SC-02 | SDD-04 (part), SDD-006, SDD-013 (tasks) | Migration v13 `tasks`, `task_dependencies`, `task_runs` (with `checkpoint_ref`); Rust state machine; Tasks list in Agents sidebar | Task survives session close and app restart; illegal transitions rejected; cycles rejected; stale `running` runs become `interrupted` on start; W8 unaffected | SC-01 |
| SC-03 | SDD-010 prerequisite, CE-08 prerequisite | Review runs, findings (status open/resolved/dismissed), approvals in SQLite, optionally linked to a task run; import from localStorage once | Existing reviews visible after upgrade; approval still refused on changed tree; findings never show Passed for unchecked categories | SC-02 (run link) |
| SC-04 | SDD-001/002/003/014, SDD-013 (specs) | `.nostd/specs/SPEC-NNN-slug/*.md`, v14 spec/revision/requirement/AC/binding tables, parser, Specs list + editor | Round-trip keeps unknown sections; save with stale hash refused; export has no absolute paths/secrets | SC-01 |
| SC-05 | SDD-007, SDD-02 | Read-only Spec Kit discovery + import preview | Zero writes (fixture tree hashed before/after); works without `specify`; unsupported layout reported, raw content kept | SC-04 |
| SC-06 | SDD-004 (rest), SDD-005, SDD-05 | Plans, approvals bound to revision hash, workflow mode in Execution settings, gates in Rust, persisted stage runs | Direct mode behaviour unchanged (existing e2e); SDD task cannot start before required approvals; editing a spec marks plan/task approvals stale | SC-02, SC-04 |
| SC-07 | CE-02 | `context.db` FTS5 index, incremental via watcher, opt-in per repo; first evaluation fixtures (synthetic repos + labelled queries) | FTS5 runtime test; add/edit/delete/rename/branch switch reflected; cancellation latency measured against the 250 ms target, not assumed; deny list enforced; removing a repo deletes its rows and checkpoints the WAL (no secure-erasure claim) | SC-01 |
| SC-08 | CE-03 (lexical/path/diff/diagnostics; symbols deferred), CE-05, CE-06 | Deterministic retrieval, budget, guard, package preview in Context tab | Stable ordering; reason codes; hard cap; insufficient-budget error instead of truncating mandatory items; secrets excluded (counts only) | SC-07 |
| SC-09 | SDD-008, SDD-06 | Stage packages from task + requirement ids, user-approved attachment to session | Only authorised repos; provenance and digest shown; nothing sent without user action | SC-06, SC-08 |
| SC-10 | SDD-009, SDD-07 | Evidence records, per-repo validation command, coverage view | No evidence → unverified; waived/stale counted separately; zero applicable → N/A | SC-03, SC-06 |
| SC-11 | SDD-010/015, SDD-08, CE-08 | Reviewer gets approved REQ ids + package; findings link REQ ids; drift propagation; approval fingerprint = tree id + spec/plan revision hashes + target ref | Changed spec/source/base marks dependants stale; bounded rounds; approval single-use per fingerprint | SC-03, SC-09, SC-10 |
| SC-12 | SDD-011, SDD-09, CE-04 (scoped cross-repo retrieval over declared W7 edges; inferred graph deferred) | Spec tasks drive W8 per-repo sessions; cross-repo retrieval within scope | Per-repo review and approval; partial failure shown with recovery; no unrelated root access | SC-02, SC-09 |
| SC-13 | SDD-012, SDD-10 | Optional Spec Kit init/upgrade/command integration | Tested version × provider matrix; preview + approval; never `--force` | SC-05 |
| SC-14 | CE-07 | Approved engineering memory and checkpoints | Pending until approved; stale on source change; delete/export | SC-08 |
| SC-15 | CE-09 | CLI / stdio MCP over the same core; provider attachment only through supported transports, manual fallback otherwise | Read-only tools; scope enforced; no network listener; no credential interception | SC-08 |
| SC-16 | SDD-016, SDD-11 | Ops links (PRs, CI) and UI polish | Both themes, narrow layouts | SC-10 |
| SC-17 | SDD-12, CE-10 | Benchmarks and hardening, incl. spec-list and retrieval latency targets | Reproducible fixtures, raw data, negative results reported | SC-11 |
| SC-18 | CE-11 | Optional local semantic retrieval | Opt-in, measured benefit only | SC-17 |

SC-18 optional semantic retrieval: deferred — not built; revisit only if SC-17 shows lexical retrieval falls short (CE §6).

## 5. Resource and compatibility constraints

- No new always-on process. Indexing runs only for repositories the user enables and stops when the workspace closes.
- No new crate in the dependency graph for SC-01…SC-06: content hashes use `sha2`, already in `Cargo.lock` transitively (making it direct needs a license/SBOM refresh). SC-07 needs no new crate if the FTS5 runtime test passes. Tree-sitter is deferred until retrieval quality is measured.
- Large text (spec bodies, package content) stays out of Pinia stores; lists carry ids and summaries, detail views load on demand.
- Every migration is additive (v13+), in the existing single transaction, with an upgrade test from a v12 database.
- Existing workflows that must not regress: direct sessions, W8 workspace tasks, review/approve/commit/publish, composer controls, workspace import/export.

## 6. Implemented defaults (kept out of the proposal documents)

SC-08 implementation defaults (tunable, not measured): Economy 6k budget, 15 lexical candidates, 2 files per path term, 8 changed files; Balanced 12k, 40 / 5 / 20; Performance 12k, 30 lexical, 10 changed files located without running `git diff` (unless the diff is requested), 3 s time bound; Precision 24k, 80 / 8 / 40, tests/docs/contracts allocation 2.5k (code 5k) at the 12k reference; Manual uses explicit paths only (plus mandatory root `AGENTS.md` / `CLAUDE.md`). Allocations at 12k: instructions 2k, code 6k, tests/contracts 1.5k, diff/diagnostics 1k, manifest reserve 0.5k, scaled linearly with the budget; the unused 1k memory share and any unused category space go to the next best candidates under the hard cap. Token estimates are `chars/4-estimate`.
