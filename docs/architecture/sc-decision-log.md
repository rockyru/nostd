# SC series — decisions made autonomously (owner asleep, 2026-11-28)

Owner instruction: finish the plan PR by PR, follow my recommendations on open questions, record them here.

| # | Slice | Question | Decision | Why |
|---|---|---|---|---|
| 1 | all | Merge each PR or stack them? | Merge each to `main` after CI is green and an independent review is addressed | Later slices depend on earlier ones; 18 stacked PRs would be hard to review and merge |
| 2 | SC-00 | ADR 0003 approval | Treated as accepted (status changed to Accepted, owner-delegated) | Owner told me to follow my recommendations |
| 3 | SC-00 | Defer symbol extraction / inferred code graph (CE-03/CE-04 parts) | Deferred, as recommended | No baseline yet showing lexical retrieval is insufficient |
| 4 | SC-01 | Error kinds / base-ref rules | NotFound for unknown or non-member ids; InvalidPath for swapped roots; base refs follow git check-ref-format rules more strictly than before | Safe default; prevents raw git errors later |
| 5 | SC-02 | What does "archive" mean for a task? | Archive = move to `canceled` (shown as Archived), restorable to `backlog` | No extra state needed |
| 6 | SC-02 | What happens to a task whose run was interrupted by an app restart? | Run → `interrupted`, task → `blocked` with a reason; never auto-completed | Spec: never assume an interrupted run succeeded |
| 7 | SC-02 | Starting a session from a task | Not added; a "Record run" control links an existing live session | Keeps composer and Direct mode unchanged |
| 8 | SC-02 | Can a task be set to Running by hand? | No. A task reaches Running only by starting a run; restart moves any Running task with no live run to Blocked | Never show fabricated status |
| 9 | SC-07 | FTS table design | Contentless FTS5 (source text stored once); snippets cut in Rust | Halves index size |
| 10 | SC-07 | `sha2` as a direct dependency | Added at the version already in Cargo.lock (SBOM unchanged) | No new crate in the graph |
| 11 | SC-07 | `.npmrc` / `.nostd/` handling | `.npmrc` always denied; `.nostd/` denied except `.nostd/specs/` | Safer than token sniffing |
| 12 | SC-07 | Disable vs clear an index | Disable keeps rows but hides them; Clear deletes rows and checkpoints the WAL | Re-enabling is cheap; deletion is explicit |
| 13 | SC-07 | Watchers after an app restart | Index shows "Stale" until the user re-indexes; watchers aren't restored automatically | No idle work without user action |
| 14 | SC-07 | Watcher-triggered rescans | Limited to one per 30 s per repo (manual Index/Rebuild is not limited) | Prevents build output from causing constant scans |
| 15 | SC-02 | Task state when its last run ends | completed run → awaiting approval; failed → failed; canceled → blocked. Never auto-completed | Human approval stays the last step |
| 16 | SC-03 | What is stored per review run? | The whole run document (incl. report) plus a findings table; UI renders exactly as before | Zero visual change for existing reviews |
| 17 | SC-03 | Backend approval checks | Rust also refuses approval if the review isn't the newest for its session, has open findings ≥ min severity, or is a PR review (UI already blocked these) | Gates enforced server-side, not only in UI |
| 18 | SC-03 | Retention | Keep up to 1,000 runs; UI loads newest 100 | Bounded storage and memory |
| 19 | SC-03 | Malformed review text | Text from the reviewer, git or the user is cleaned and truncated rather than rejected; rejected legacy rows kept in a backup localStorage key | A finished review must stay committable; no data loss |
| 20 | CI fix (#94) | Hidden files when ripgrep is absent | The git-ls-files fallback now skips hidden paths like ripgrep does | Found by main CI (no rg on runner) |
| 21 | process | One PR per slice? | SC-09+SC-10 and SC-11+SC-12 ship as paired PRs (one commit per slice) | Tightly coupled slices; halves review/CI round trips |
| 22 | SC-08 | Secret detection for context packages | New `contains_likely_secret` uses only high-confidence detectors (the log redactor would exclude ordinary code like `password: string`) | Avoids excluding normal source while still blocking real secrets |
| 23 | SC-08 | Manual strategy | Still includes the mandatory AGENTS.md/CLAUDE.md plus explicit paths; added a "Paths" field and a diff toggle | Manual would otherwise be unusable |
| 24 | SC-08 | Retrieval time bound reached | Returns partial results with a warning, not an error | Spec: return partial results with explicit errors |
| 25 | SC-08 | GitGuardian flagged fake test credentials (#96) | Closed #96, rebuilt as one clean commit with runtime-built test secrets; no force-push | AGENTS.md forbids force-push; the 7 GitGuardian incidents are fake values and can be resolved as false positives in the dashboard |
| 26 | SC-08 | Implementation defaults written into `docs/context-engineering.md` | Moved to audit §6; your proposal docs stay unedited | Spec says keep proposal distinct from implementation status |
| 27 | SC-04 | Clarification answers | Stored in SQLite only; Markdown never patched (an `Answer:` line in the file wins) | Never rewrite user content |
| 28 | SC-04 | Hand-edited manifest state | Trusted only up to `awaiting_approval`; higher starts as `draft` | Approvals can't be forged by editing a file |
| 29 | SC-04 | Spec editor | Plain textarea + sanitized preview, not Monaco | Simpler, no editor-instance lifecycle risk |
| 30 | SC-04 | File watching for specs | No new watcher; list re-scans by size/mtime, opening re-hashes | Avoids extra idle work |
| 31 | SC-18 | Build optional local semantic retrieval now? | **Not built.** Deferred until SC-17 benchmarks show lexical retrieval falls short | CE spec: adopt only if benchmarks show incremental value; would need a new ML dependency and a model download |
| 32 | SC-13 | Spec Kit CLI isn't installed on this machine | Not installed by nostd (no network installs); integration tested against a fake `specify` test double; compat matrix marks real releases untested | Don't install tools or claim untested compatibility |
| 33 | SC-13 | Running `/speckit.*` commands | Inserted into a session's composer draft for the user to send; never run as shell | Spec: no slash commands as shell; user-directed |
| 34 | SC-05 | Spec Kit id conventions / feature.json shape (undocumented) | Read only a `feature_directory` key; FR-/SC-/T ids treated as unverified conventions; to confirm against a pinned release | Official docs don't state them |
| 35 | SC-05 | Imported Spec Kit specs | Read-only in nostd (archive/restore only); external files stay the source of truth | Spec: never rewrite external artifacts |
| 36 | SC-06 | Approved spec edited afterwards | Spec → `clarifying`, approvals superseded, plans `stale`; stale plans need an edit + re-approval | Approval binds to exact content |
| 37 | SC-06 | Spec Kit spec approval | Allowed from draft/clarifying/awaiting_approval; on-disk spec.md must match the imported revision; no writes | Imports have no manual state transitions |
| 38 | SC-06 | Direct-mode tasks | No gates, no file reads, no stage records | Direct must be unchanged |
| 39 | SC-06 | What do gates actually block? | Gates block recording/starting a **task run**; free composer sessions are never blocked (consistent with SC-02). Plan gate uses the latest approved plan revision of the linked spec | Each plan save creates a new revision; avoids stale links |
| 40 | SC-10 | Validation commands sandboxing | User-click only, argv shown, allowlisted programs, no shell, stripped env, process-group kill; **network not blocked** (no OS sandbox) | Documented limitation; same trust as running the command in your terminal |
| 41 | SC-10 | Waivers | Added a kind (waived / not_applicable); a waiver counts only for the spec.md hash it was made for | Edits to the spec invalidate waivers |
| 42 | SC-11 | When is a review "task-linked"? | Only when the session's newest task run belongs to a task whose spec is approved for the current spec.md; otherwise review is exactly as before | One rule for prompt and fingerprint; no surprise changes |
| 43 | SC-11 | "No progress" in the fix loop | Compared by category + normalised title + file (finding ids change each report) | Ids aren't stable across reviews |
| 44 | SC-12 | Integration review findings | Stored as an advisory review run linked to the task; can never be approved/committed | Commit/publish stays per repo with its own approval |
| 45 | SC-13 | Integration key validation | Also refuse keys starting with `-` (the plain regex accepted `--force`) | No option injection |
| 46 | SC-14 | Memory proposals from tasks | Stored as origin `user`, status pending; `agent_proposal` reserved for a future MCP slice | No agent writes without a structured transport |
| 47 | SC-15 | Distributing the `nostd-context` CLI | Built from source, not bundled with the app; MCP registration docs labelled untested examples | Don't edit your provider configs or claim tested compatibility |
| 48 | SC-15 | Stale index in CLI | Refused (exit 4) unless `--allow-stale` | No silently outdated answers |
| 49 | SC-17 | Agent/provider outcome benchmarks | Not run (need real provider runs with your consent); protocol documented | No fabricated outcome claims |
| 50 | SC-17 | Hardening found `context_search` returning secret-looking raw snippets | Fixed: such snippets withheld in app, CLI and MCP | Real bug found by adversarial test |
