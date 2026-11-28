# ADR 0003: Foundation for the Specification and Context Engines

- **Status:** Accepted (owner-delegated, 2026-11-28)
- **Date:** 2026-11-28
- **Inputs:** [spec-driven.md](../spec-driven.md), [context-engineering.md](../context-engineering.md), [SDD-00/CE-00 audit](../architecture/sdd-ce-00-audit.md), [MASTER_PLAN.md](../MASTER_PLAN.md) §21–§22

## Context

Two proposals add spec-driven development (SDD) and a context engine (CE) to nostd. Both say they are unreconciled with the source tree. The audit found that the multi-repository foundation (W1–W12), sessions, worktree isolation, independent review with change-set binding, and Git/GitHub publishing already exist. Persistent tasks, specs, a code index, traceability and persisted review state do not. Both proposals overlap with each other and with existing code (strategies, review, orchestration). This ADR fixes the shared decisions so later slices do not build parallel systems.

## Decisions

1. **One scope resolver.** A typed `RepoScope { workspace_id, repo_ids, primary_repo_id?, base_refs }` is resolved in Rust only, built on `grouped_repo_root` and `git::allowed_agent_dir`, plus the check they lack today: every repository id must belong to the *given* workspace (they currently accept a repository in any workspace). Task, spec, context and review IPC all take scope ids and re-resolve them; no command accepts a raw path or infers scope from agent text.

2. **Tasks are the parent entity; W8 stays.** New `tasks`, `task_dependencies`, `task_runs` tables (migration v13). A task may have no spec (direct mode). A run references a session id and never owns task identity. W8 `workspace_orchestrations` gains a nullable `task_id`; there is one orchestrator. Task DAG validation reuses the cycle algorithm in `workspace/dependency_graph.rs`, generalised over string ids. State transitions are enforced in Rust with an optimistic `revision` column; on startup, runs left `running` become `interrupted`. W8 rows keep their own `failed` state (CHECK constraint) until SC-12 links them to task runs. Each run records a `checkpoint_ref` (base and head revision).

3. **Review state moves to SQLite before traceability.** Review runs, findings (with `open | resolved | dismissed`), dismissal reasons and commit approvals move from localStorage to SQLite with a one-time import. The `review_tree_id` fingerprint stays the content binding. SC-11 extends the approval fingerprint to tree id + approved spec/plan revision hashes + target ref, as the SDD proposal requires.

4. **Specs are Markdown first.** Native specs live in `<repo>/.nostd/specs/SPEC-NNN-slug/` (`spec.md`, `plan.md`, `tasks.md`, `acceptance.md`, `decisions.md`, `manifest.json`), with ids `SPEC-NNN`, `REQ-NNN`, `AC-NNN`. SQLite holds derived indexes, revisions (content hash), approvals and bindings (source path relative to the repo root, hash, parser version). Unknown sections and front matter are preserved byte for byte. Saves use the existing atomic write plus an expected-hash check.

5. **Spec Kit is an optional read-only adapter first.** Discovery reads `.specify/` and `specs/` without the `specify` CLI and never writes. It maps external artifacts by provenance and keeps their ids. Id syntax is not assumed (the official docs do not state it); patterns are pinned per tested release with fixtures. CLI setup/upgrade/agent commands come later (SC-13), always with preview and approval, never `--force`, never auto-running repository scripts or extensions. Native SDD never requires Spec Kit.

6. **Context index is separate and opt-in.** `context.db` in app data, its own connection on a worker thread, enabled per repository. It reuses the existing ripgrep/ignore logic and `notify` watcher. It uses FTS5 from the bundled SQLite (to be verified by a runtime test) and line/block chunks; no Tree-sitter, embeddings or new dependency until measured retrieval quality justifies it. Removing a repository or workspace deletes its index rows and checkpoints the WAL; the whole file can be deleted from Settings. No secure-erasure claim is made for SSDs.

7. **One strategy enum.** Context budgets are a property of the existing Performance/Balanced/Economy/Precision/Manual execution strategy, not a second selector. Workflow mode (`direct | plan_first | spec_lean | spec_full`) is a separate setting in the existing Execution settings dialog. Direct is the default and unchanged.

8. **No new event bus.** Keep typed named events plus `since_sequence` polling. New long operations (indexing, discovery) emit bounded progress events with an operation id and support cancellation.

9. **Context engine core stays in-tree.** `src-tauri/src/context/` holds plain Rust functions without Tauri types so it can be extracted to `nostd-context-*` crates when the CLI/MCP slice needs it. No crate split before then.

10. **Nothing is sent without the user.** Context packages and spec content reach a provider only through the existing prompt/attachment path after the user acts. No automatic cross-provider handoff, no quota fallback.

## Consequences

- SC-01 → SC-03 deliver value without any spec UI (tasks survive restarts; review history is durable), and they unblock both engines.
- `nostd.db` gains roughly 15 tables over several additive migrations; the index lives in a second file so it can be deleted or disabled without touching user data.
- Spec Kit users get discovery without nostd changing their files; write integration waits for a tested compatibility matrix.
- Deferring symbol extraction and inferred dependency graphs (CE-03/CE-04 parts marked P0 in CE) is a deliberate deviation that needs owner approval.
- Remediation bounds need no change: the auto-fix default is already 2 rounds, configurable 1–5.

## Rejected alternatives

- *Separate SDD task store next to W8 orchestrations:* two sources of truth for the same work.
- *FTS tables inside `nostd.db`:* bulk index writes would share the single connection mutex used by every command (contention risk, not measured) and the index could not be dropped as one file.
- *Vendoring or reimplementing Spec Kit templates and commands:* duplicates an MIT project that already maintains them; the adapter reads its output instead.
- *Tree-sitter in the first index slice:* adds grammar dependencies before there is a baseline showing lexical retrieval is insufficient.
