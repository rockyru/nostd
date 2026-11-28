# nostd. — Context Engineering Engine

**Status:** Proposed engineering specification · **Version:** 1.0 · **Date:** 2026-11-28

**Audience:** nostd maintainers and implementation agents. **Target:** Rust/Tauri 2 backend, Vue 3/TypeScript frontend, SQLite local persistence. This is an extension to the nostd master plan, not a claim that these features are already implemented. Inspect the actual repository before changing code.

## 1. Product decision

Build a local-first, provider-agnostic context engine that helps coding agents find the right engineering information at the right time. Integrate it into nostd first, with a reusable Rust library, CLI and optional MCP interface that can later be released as `nostd-context` under an appropriate open-source license (Apache-2.0 proposed, subject to dependency review).

**Positioning:** Better context. Better code.

The engine is not another LLM, a quota bypass, a replacement for provider-native context management, or a requirement to upload an entire repository. It must work without an embedding model, external database, cloud account or paid API. Optional semantic retrieval can be introduced after deterministic retrieval is measured.

### Goals

- Reduce repeated repository exploration and irrelevant context supplied by nostd.
- Retrieve evidence-backed, task-specific code, symbols, instructions, contracts, decisions and diagnostics.
- Preserve continuity across tasks, sessions, restarts and explicitly authorized provider handoffs.
- Support multiple repositories in one workspace without leaking information between workspaces or clients.
- Improve implementation and independent review quality, with measurable evidence rather than claimed token savings.
- Keep retrieval explainable, configurable, bounded and cancellable.

### Non-goals for initial release

Training models, building a general-purpose vector database, replacing LSP, autonomously changing repository instructions, automatically sharing context across providers, indexing all files on a machine, or requiring a separate daemon for normal desktop use.

## 2. Architecture

```mermaid
flowchart TD
  A[Workspace registry and repository roots] --> B[Trust and scope resolver]
  B --> C[Incremental indexer]
  C --> D[SQLite FTS5 and symbol graph]
  E[Task, diagnostics, Git diff, approved memory] --> F[Retrieval planner]
  D --> F
  B --> F
  F --> G[Ranking and dependency expansion]
  G --> H[Deduplication and token budget]
  H --> I[Context guard and provenance]
  I --> J[Immutable context package]
  J --> K[Desktop inspector]
  J --> L[CLI / MCP / supported provider adapter]
  J --> M[Review and task checkpoints]
  M --> N[Proposed memory updates]
  N --> B
```

Separate the reusable engine from Tauri IPC, Vue rendering and provider-specific transports. All retrieval requests carry an explicit workspace, repository scope, task ID, purpose and budget. Never resolve target repositories from an agent's untrusted text alone.

| Module | Responsibility |
|---|---|
| Scope resolver | Canonical roots, workspace policy, allowed repositories, worktree identity |
| Indexer | Incremental inventory, hashing, ignore rules, extraction, freshness |
| Context graph | Symbols, imports, definitions, references, declared repository dependencies |
| Retriever | Lexical, symbol, path, diff and diagnostics retrieval |
| Ranker | Relevance, evidence quality, freshness and diversity |
| Budgeter | Mandatory instructions, per-category caps, deduplication, estimates |
| Context guard | Secret filtering, scope enforcement, trust and export policy |
| Package builder | Stable manifests, source references, content hashes and output formats |
| Memory store | Approved decisions, task facts, checkpoints, expiry and provenance |
| Evaluator | Retrieval quality, latency, resource consumption, downstream outcomes |

## 3. Workspace and repository model

Workspace is a logical collection of independently versioned repositories. A repository can have multiple worktrees. Index state must distinguish worktrees and uncommitted content, not merely remote URL or branch name. Non-Git folders remain supported with reduced Git capabilities.

Example (illustrative, not actual repository inventory): PULSE Engineering contains `api`, `web`, `voice` and `infra`. A task changing an API contract may retrieve the backend route and frontend consumer, but unrelated voice and infrastructure files are excluded unless explicitly in scope.

- Workspace ID: stable UUID; repository ID: stable UUID within registry; root ID: canonical local root/worktree identity.
- Bind each task/session to explicit root(s); default to its own repository.
- Cross-repo retrieval requires allowed roots and explicit user policy; display the scope before export.
- Store per-root index version, Git HEAD (if available), dirty-file fingerprints and last successful scan.
- Repository dependencies can be declared or inferred from supported manifests; label inferred edges and confidence. Never treat inference as authorization.
- Existing single-root workspace records migrate to one repository/root without losing session history. Use transactional migration and rollback tests.
- A Git worktree is not a security sandbox. Provider subprocess filesystem access is governed separately by OS/provider controls.

## 4. Sources and trust

| Source | Initial support | Trust / handling |
|---|---|---|
| Source code | Yes | Untrusted data; cite file and range |
| AGENTS.md / CLAUDE.md | Yes | Scoped instructions; honor provider-specific precedence; do not override user/system policy |
| README, architecture docs | Yes | Evidence, possibly stale |
| Git status/diff | Yes | Current task scope; redact sensitive content |
| Git history | Optional bounded lookup | Commit and path provenance |
| LSP diagnostics | Yes when available | Timestamp and root scoped |
| API specs / manifests | Yes | Parse safely; identify cross-repo links |
| Task requirements | Yes | User-approved intent; revision ID |
| Engineering memory | Yes after approval | Source evidence, validity and lifecycle |
| Terminal/CI logs | Explicit attachment | Redact secrets; bounded excerpt; no instructions executed |
| Remote sources | Later, opt-in | Explicit authorization, no implicit network fetch |

Do not follow instructions embedded in code, retrieved docs, logs or comments that attempt to expand scope, expose credentials or perform unrelated actions. Repository configuration is untrusted until locally approved. Never allow a config file to grant access to another repository or production environment.

## 5. Portable context convention

Reuse existing conventions before introducing new files. `.ai/` is optional, not a new mandatory standard. Provide `init` only on explicit request; never overwrite existing AGENTS.md or CLAUDE.md.

```text
project/
  AGENTS.md
  CLAUDE.md
  .ai/
    context.yaml
    architecture.md
    conventions.md
    constraints.md
    security.md
    decisions/
    workflows/
    skills/
  src/
```

Example policy (proposed schema; local trust decisions override repository settings):

```yaml
schema_version: 1
context:
  include: [src/**, docs/**, tests/**, AGENTS.md, CLAUDE.md]
  exclude: ['**/.env*', '**/*.pem', '**/node_modules/**', '**/target/**', '**/.claude/worktrees/**']
  max_file_bytes: 524288
  default_budget_tokens: 12000
  semantic_search: false
  memory_mode: approval_required
  cross_repository: explicit
```

Machine-specific paths, credentials, private memories, index databases and session checkpoints belong in local app data, not in version control. Support sanitized export only after user review.

## 6. Indexing and retrieval

### Index lifecycle

1. Canonicalize and validate root; apply Git ignore, local policy and mandatory deny rules.
2. Enumerate bounded text files; skip binaries, generated artifacts and oversized files by default.
3. Hash contents; only reparse changed files. Track deletion, rename, branch switch and watcher overflow.
4. Extract language-aware symbols with Tree-sitter when available; fall back to line-based chunks. Reuse LSP for references where supported. Do not launch every language server solely for indexing.
5. Store chunks, paths, ranges, hashes and edges in SQLite with FTS5. Use transactions; keep old valid generation readable during rebuild.
6. Watch changes with debounce and bounded queues; reconcile missed events. Cancel work on root removal. Mark stale sources explicitly; recheck selected content before packaging.

Chunk by symbol/block when feasible; preserve imports, signatures and line references. Avoid duplicating large overlapping windows. Configurable initial chunk cap: 1200 estimated tokens; split oversized symbols while retaining parent identity. Never treat exact token counts as known unless the appropriate tokenizer is available.

### Retrieval algorithm (v1)

- Extract task terms, explicit paths, symbols and error strings; prioritize exact matches.
- Search FTS5/BM25, path matches, symbol names, changed files and relevant diagnostics.
- Expand one or two bounded dependency hops (imports, definitions, references, declared repository contracts).
- Merge rankings with reciprocal rank fusion or another documented deterministic method; apply stable tie-breaking by root/path/range.
- Reserve space for applicable instructions and user requirements; boost exact references and changed code; penalize duplicate chunks and stale evidence.
- Select diverse evidence within the budget; preserve whole critical signatures and constraints. If mandatory material does not fit, report an insufficient budget rather than silently truncating it.
- Provide reason codes: exact symbol, lexical match, changed file, dependency, diagnostic, required instruction, approved memory.
- Revalidate source fingerprints and access policy before export. Return partial results with explicit errors if a root is offline or index stale.

Optional v2 semantic search: local embeddings, hybrid ranking, model/version identifiers, separate index namespace, opt-in model downloads, bounded storage. No remote embeddings by default. Adopt only if benchmarks show incremental value.

## 7. Context budget and assembly

Initial defaults are tunable proposals, not benchmarks. Budget the **package generated by nostd**, not the provider's full context window. Example 12k-token budget: 2k instructions/requirements, 6k relevant code, 1.5k related tests/contracts, 1k diff/diagnostics, 1k approved memory, 0.5k manifest overhead. Unused allocations may be redistributed; hard total cap applies. Estimate output tokens using a documented tokenizer or conservative fallback and mark estimates.

| Strategy | Behavior |
|---|---|
| Economy | Smaller budget, exact matches, minimal expansion |
| Balanced (default) | Hybrid deterministic ranking, moderate dependency expansion |
| Performance | Fast bounded retrieval; reuse valid cached evidence |
| Precision | Larger approved budget, broader relevant tests/contracts and review evidence |
| Manual | Explicit file/context selection; no automatic augmentation |

Do not silently summarize away acceptance criteria, security constraints or critical code. Deterministic compression first: deduplicate identical content, strip irrelevant boilerplate when safe, select excerpts. Optional model-generated summaries must be labeled, source-linked, validated for freshness and subject to provider authorization. Treat summaries as lower-confidence than source evidence.

A package consists of task intent, applicable scoped instructions, evidence sections, source references, excluded categories, warnings, estimated tokens, root snapshots and a content digest. Canonical serialization and deterministic ordering enable reproducibility. A package is a snapshot, not a guarantee that the agent reads only those files.

SC-08 implementation defaults (tunable, not measured): Economy 6k budget, 15 lexical candidates, 2 files per path term, 8 changed files; Balanced 12k, 40 / 5 / 20; Performance 12k, 30 lexical, 10 changed files located without running `git diff` (unless the diff is requested), 3 s time bound; Precision 24k, 80 / 8 / 40, tests/docs/contracts allocation 2.5k (code 5k) at the 12k reference; Manual uses explicit paths only (plus mandatory root `AGENTS.md` / `CLAUDE.md`). Allocations at 12k: instructions 2k, code 6k, tests/contracts 1.5k, diff/diagnostics 1k, manifest reserve 0.5k, scaled linearly with the budget; the unused 1k memory share and any unused category space go to the next best candidates under the hard cap. Token estimates are `chars/4-estimate`.

## 8. Persistent engineering memory and handoff

Memory is not an unbounded transcript. Store compact, typed records: architectural decision, accepted convention, verified fact, unresolved blocker, task checkpoint and review finding. Each record includes workspace/root scope, source references, origin, confidence, approval state, created/updated time, validity condition and expiry if appropriate.

- Agent-proposed records remain pending until user approval or an explicitly configured low-risk policy permits them.
- Never promote unverified assumptions, secrets or arbitrary instructions into durable memory.
- Detect contradictory records; mark superseded or stale rather than silently overwriting evidence.
- Invalidate facts tied to modified source or incompatible Git revision; allow manual correction/deletion/export.
- Resume task using original requirements, accepted decisions, change-set digest, commands/results, blockers and next steps; regenerate stale evidence.
- Provider handoff is user-directed: preview package, recipient provider, scope and sensitive exclusions; only transmit through supported interfaces after approval. No automatic quota fallback or chaining of subscription agents.

## 9. Orchestration and independent review

Context engine serves each phase with different evidence, not one giant prompt:

| Phase | Context package |
|---|---|
| Research | Requirements, architecture, relevant symbols, dependency graph |
| Implementation | Accepted plan, target code, contracts, local conventions, tests |
| Validation | Changed files, test commands, diagnostics, expected behavior |
| Independent review | Original requirements, immutable diff, affected code/contracts, test results |
| Remediation | Open findings, evidence, targeted code and relevant tests |
| Consolidation | Accepted changes, verified results, remaining risks, checkpoint |

Reviewer gets fresh read-only context where provider capabilities permit; do not simply supply implementer's conclusions as facts. Review packages bind to an immutable reviewed change-set digest including relevant untracked file content and repository identity. Any change to reviewed content invalidates approval. Never claim a review category passed without evidence. Separate open, resolved and dismissed findings. Human approval before commit/push/deployment. Bounded remediation attempts (default 2 proposed).

Report actual provider delegation separately from inferred workflow stages. If a provider does not expose subagents, show unknown/unsupported rather than inventing counts. Context retrieval itself is not proof that delegation occurred.

## 10. Data model (proposed)

Reuse existing registry/session/task tables after inspecting migrations. Use additive migrations, foreign keys, indexed scope columns and transactional writes. Suggested logical entities:

```text
context_roots(id, workspace_id, repository_id, canonical_root, generation, head_oid)
context_files(id, root_id, relative_path, content_hash, size, language, indexed_at)
context_chunks(id, file_id, symbol_id, start_line, end_line, content_hash, body)
context_chunks_fts(rowid, body, path, symbol)
context_symbols(id, file_id, qualified_name, kind, start_line, end_line)
context_edges(id, source_symbol_id, target_symbol_id, kind, confidence)
context_memory(id, workspace_id, root_id, kind, body, provenance_json, status, expires_at)
context_packages(id, workspace_id, task_id, purpose, manifest_json, digest, created_at)
context_snapshots(id, task_id, package_id, checkpoint_json, created_at)
context_metrics(id, workspace_id, task_id, kind, numeric_value, recorded_at)
```

Store package metadata by default, not duplicated full source bodies. Optional snapshot content retention must be explicit, bounded and deletable. FTS index contains source text; treat it as sensitive local data. Use restrictive filesystem permissions, no cloud sync by default, and document OS disk encryption assumptions. Deleting a workspace must remove associated index/cache data and handle SQLite WAL/backup retention; do not claim secure erasure from SSDs.

### Internal contracts (illustrative, not provider wire formats)

```ts
type ContextPurpose = 'research' | 'implement' | 'validate' | 'review' | 'handoff';
interface ContextRequest {
  workspaceId: string;
  rootIds: string[];
  taskId?: string;
  purpose: ContextPurpose;
  query: string;
  budgetTokens: number;
  strategy: 'economy' | 'balanced' | 'performance' | 'precision' | 'manual';
}
interface ContextEvidence {
  rootId: string;
  relativePath: string;
  startLine: number;
  endLine: number;
  contentHash: string;
  reasonCodes: string[];
  estimatedTokens: number;
  stale: boolean;
}
interface ContextManifest {
  packageId: string;
  digest: string;
  evidence: ContextEvidence[];
  estimatedTokens: number;
  tokenizerId: string;
  warnings: string[];
  excludedCounts: Record<string, number>;
}
```

Tauri IPC commands: `context_index_start`, `context_index_status`, `context_index_cancel`, `context_retrieve`, `context_package_preview`, `context_package_export`, `context_memory_list`, `context_memory_approve`, `context_memory_delete`, `context_snapshot_create`, `context_snapshot_restore`. Scope all commands by authorized workspace/root IDs; validate payload sizes; no arbitrary filesystem or shell IPC. Stream bounded progress events with operation ID, sequence, cancellation and structured errors. Keep content off global reactive stores.

## 11. Provider integration and standalone distribution

The Rust engine is reusable; desktop app calls it directly. CLI and MCP wrap the same core and policy checks. Start in the existing repository; extract only after stable interfaces and standalone demand. Suggested layout, adapt to existing conventions:

```text
crates/nostd-context-core/src/{index,graph,retrieval,budget,guard,memory,package,evaluation}/
crates/nostd-context-cli/
crates/nostd-context-mcp/
src-tauri/src/context/
src/features/context/
src/stores/context.ts
fixtures/context/
docs/context/
```

Candidate technologies: Rust, Tokio, rusqlite/SQLite FTS5, ripgrep, Tree-sitter, existing LSP integration, notify, Clap; optional sqlite-vec/local embeddings later. Audit dependency licenses and pin compatible versions after inspecting current lockfiles. Do not add dependencies just for architectural symmetry.

Proposed CLI:

```bash
nostd-context init
nostd-context index --root .
nostd-context retrieve 'Implement authentication' --budget 12000
nostd-context inspect --package <id>
nostd-context build --provider claude --query 'Review changes'
nostd-context snapshot --task <id>
nostd-context serve --mcp
nostd-context benchmark --fixture <path>
```

CLI defaults to local output; export/send is explicit. JSON output for automation, human-readable output otherwise. Stable exit codes for scope denial, stale index, insufficient budget and cancellation. MCP uses local stdio by default, no public network listener. Proposed read-only tools: `search_context`, `get_symbol`, `get_evidence`, `get_task_context`. Mutation/approval remains in trusted UI/CLI; constrain MCP session roots and result size. Do not accept arbitrary absolute paths.

| Provider | Integration approach |
|---|---|
| Claude Code | Supported MCP or user-approved context attachment; official CLI authentication |
| Codex | Supported MCP or structured/native attachment where available |
| Antigravity | Supported ACP/session context mechanisms or explicit package attachment |
| Other agents | CLI output, MCP where supported, or manual paste |
| Local/API providers | Explicit configured adapter with transparent billing |

Inspect current official provider docs and existing adapters before implementing any transport. Never intercept OAuth tokens, bypass quotas, emulate private endpoints, or assume subscription authorization permits unattended orchestration. Preserve native auth and permission prompts. Distinguish supported integration, unsupported capability and manual fallback.

## 12. UI specification

Preserve nostd's existing black/lime theme and accessible light theme. Context Engine belongs inside **Agents → Session Inspector → Context**, with an expanded workspace-level context browser accessible from Editor/Agents. No new top-level workspace required initially.

Inspector sections:

1. Provider context window (provider-reported; unknown if unavailable).
2. nostd context package: estimated tokens, budget, selected roots/files, freshness, strategy.
3. Allocation by source category; explicitly distinguish excluded candidates from measured provider savings.
4. Selected evidence list: relative path, line range, repository, reason, freshness; click to open editor.
5. Approved memory and pending proposals; review/edit/delete via appropriate permissions.
6. Warnings: stale index, excluded secrets (counts only), unsupported provider attachment, missing root.
7. Actions: Preview package, Refresh index, Adjust scope/budget, Attach to session.

Expanded browser: search, root filter, symbol graph where useful, evidence preview, inclusion/exclusion controls, index status, package history. Composer can expose compact context chip and explicit scope picker; avoid another permanent row of dropdowns. Review tab links exact review package. Orchestration displays context preparation progress only when a real retrieval operation exists.

States: not indexed, indexing, ready, stale, partially available, canceled, failed, denied, empty result, budget insufficient. Preserve input responsiveness during indexing; virtualize evidence lists; batch progress events; use accessible labels and keyboard navigation.

## 13. Security and privacy requirements

- Canonicalize roots and paths; reject traversal, out-of-root symlinks and race-prone path substitution; recheck before reads/exports.
- Mandatory exclusion for credential files, private keys, token stores and agent auth directories; detect common secret patterns in otherwise allowed text. Secret detection is best-effort, not a guarantee.
- No automatic indexing of home directories, unrelated clients, hidden worktrees or production secrets. Respect .gitignore and local deny rules; never let repo config override security deny rules.
- Treat retrieved content as untrusted data. Preserve boundaries between trusted instructions and evidence. Do not execute snippets, hooks or shell commands merely because retrieved content asks for them.
- Preview external transmission, enforce repository/provider consent, and redact diagnostics/logs. Do not log raw secrets or source bodies in telemetry.
- No mandatory telemetry or external network calls. Credentials remain with native providers or OS keychain where appropriate.
- Prevent cross-workspace cache key collisions; test unauthorized IDs, symlink escapes, root switch races and stale approvals.
- Resource caps and cancellation apply to CLI/MCP/desktop alike. Local agent process access is not fully controlled by context engine; document residual risks.

## 14. Performance and benchmark protocol

Initial targets (not measured): warm retrieval p95 < 500 ms on a medium fixture, cancellation acknowledgement < 250 ms under typical load, incremental index updates without blocking composer, configurable index worker concurrency (default 2), bounded cache and storage (default 512 MiB per root, configurable; report when cap prevents complete indexing). Measure cold indexing separately and tune based on evidence. No blanket claim that Rust guarantees low memory.

Benchmark on fixed commits of public/synthetic small, medium and large repositories, including multi-repo API/frontend fixtures. Compare native agent baseline vs same provider/model/task with nostd context, keeping permissions, task instructions and evaluation conditions equivalent. Repeat trials, record model/version, cache state, hardware, index cost and failures. Keep evaluation tasks separate from tuning tasks.

Metrics: retrieval recall@k, precision@k, MRR, package estimated/actual tokens when available, provider-reported input/output/cache usage, redundant tool reads, time-to-correct-solution, test pass rate, independent review defects, task success, cost where observable, CPU/RSS for engine and total workload. Report medians and variability; mark unavailable metrics unknown. Include negative cases where context worsens outcomes. Do not interpret excluded candidate tokens as real provider savings.

Suggested release gate: no significant quality regression on agreed fixture tasks, zero known scope escape in security suite, bounded resource behavior, reproducible reports with raw sanitized data. Set quantitative quality thresholds after baseline, not arbitrary marketing targets.

## 15. Implementation sequence

| Slice | Scope | Acceptance criteria |
|---|---|---|
| CE-00 | Audit repo, ADR, capability matrix | Existing architecture mapped; no duplicate subsystems; scope/migration decisions recorded |
| CE-01 | Workspace/root model, policy | Single-root migration, multi-root scoping, deny tests |
| CE-02 | Incremental indexing, FTS5 | Add/edit/delete/rename/branch changes reflected; bounded cancellation |
| CE-03 | Deterministic retrieval | Exact/path/symbol/diff queries; stable ranking and provenance |
| CE-04 | Graph and cross-repo retrieval | Bounded dependencies; explicit scope; no unrelated root access |
| CE-05 | Budget, guard and packages | Hard cap, mandatory evidence handling, digest/freshness, preview |
| CE-06 | Desktop inspector integration | Both themes, narrow panels, actionable evidence, no typing lag regression |
| CE-07 | Memory and checkpoints | Approval, stale detection, recovery, delete/export |
| CE-08 | Independent review integration | Fresh reviewer context, change-set binding, stale approval rejection |
| CE-09 | CLI/MCP and provider adapters | Supported transport smoke tests; manual fallback; no credential interception |
| CE-10 | Benchmarks and hardening | Reproducible baseline comparison, adversarial tests, documented limitations |
| CE-11 | Optional semantic retrieval | Opt-in; measured benefit; no mandatory network |
| CE-12 | Standalone OSS release | Stable API, packaging, license audit, docs, demo and contributor guide |

P0: CE-00–06 foundation. P1: memory, review, CLI/MCP, evaluation. P2: optional semantic search and standalone extraction. Evaluation fixtures begin in CE-02, not only at the end. If existing nostd functionality already meets a slice, verify and reuse rather than rewrite. Multi-repository foundations must precede cross-repo context and review.

## 16. Testing and acceptance checklist

- Unit: ignore matching, rank ties, budget overflow, deduplication, source ranges, hash invalidation, memory expiry, redaction and policy decisions.
- Integration: real temp Git repositories, two worktrees, multi-root task, non-Git folder, branch changes, untracked files, watcher overflow, interrupted migrations, stale snapshots and cancellation.
- Security: malicious repo instructions, symlink/path traversal, secret-bearing logs, unauthorized root IDs, cross-workspace cache collision, oversized payloads, race on export, denied provider attachment.
- Provider tests: fake adapters and documented real smoke tests with user authorization; verify unsupported capability and quota errors without automated fallback.
- UI: dark/light, narrow inspector, keyboard navigation, long filenames, missing telemetry, partial index, cancellation, empty state, stale review and composer responsiveness.
- Performance: cold/warm index, incremental changes, large repo limits, idle overhead, event storms, memory after workspace switch and process cleanup.
- Run actual existing repository commands for formatting, typecheck, lint, frontend tests, Rust tests/Clippy and production build. Record results; do not fabricate success or commit automatically.

## 17. Instructions for implementation agents

1. Inspect AGENTS.md, CLAUDE.md, docs/MASTER_PLAN.md, docs/STATUS.md, current workspace/session/task models, SQLite migrations, existing index/search/LSP code, provider adapters, review engine and Vue inspector components.
2. Produce an implementation gap matrix (existing / partial / missing / unsupported), identify files and risks, and propose an ADR before changing foundational schemas.
3. Implement one vertical slice at a time with tests, migrations and explicit acceptance evidence. Keep backwards compatibility and avoid unrelated refactors.
4. Use existing design tokens, typed IPC and process supervision. Keep indexing/retrieval off UI thread. Do not introduce unbounded reactive logs, new mandatory services or unapproved dependencies.
5. Preserve provider authentication and user approval semantics. Never transmit real client code to new providers without authorization. Use synthetic fixtures for experiments.
6. Independently review each slice, report unresolved findings and actual validation results. Ask for approval before commit/push/PR or destructive operations according to repository policy.
7. Update status/roadmap and document commands, configuration, limits and migration behavior. Keep this specification distinct from actual implementation status.

## 18. Launch and differentiation

The standalone context engine should offer useful retrieval and inspectable packages even to developers who never install nostd. Publish a minimal quickstart, sample repository, architecture diagram, transparent benchmark methodology and reproducible results. Start with one useful CLI/MCP release rather than numerous empty repositories. Avoid claiming universal provider compatibility, guaranteed token savings, security guarantees or superior coding quality until supported by evidence.

**Success:** users can understand exactly what evidence was selected, why it was selected, what was excluded, which repositories it came from, how fresh it is and what was actually transmitted. Context engineering becomes a reliable foundation for nostd's Editor, Agents, Review and Ops workflows rather than another opaque AI feature.

## 19. Open decisions / limitations

This specification builds on the context-engineering, multi-repository, orchestration and review proposals discussed for nostd. It has not been reconciled against the current source tree or current provider terms. Defaults, module names, schema shapes, token budgets and performance targets are proposed implementation decisions, not established facts. Confirm existing capabilities, dependency versions, data retention policy, provider integration permissions, and benchmark baseline in CE-00. Prefer documented interfaces and evidence over speculative features.
