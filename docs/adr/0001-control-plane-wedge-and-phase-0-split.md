# ADR 0001: Control-Plane Wedge, Phase 0 Split, and Phase 0A Stack

- **Status:** Accepted (Owner-approved 2026-11-26)
- **Date:** 2026-11-26
- **Scope:** Phase 0A Architecture & Execution Sequencing

## Context

`nostd` targets a unified local-first, macOS-first workspace covering local code editing, eligible AI coding agents, SSH/server monitoring, GitHub workflows, and deployment control. Building a full IDE extension host or auditing 15+ unrelated open-source repositories before validating the desktop runtime risks premature complexity and wasted effort.

In addition:
- The `nostd` crate name is already occupied on crates.io, and `nostd.dev` is reported occupied.
- `NOSTD_MASTER_PLAN.md` (Section 5) proposes Tauri v2, Rust, Vue 3, TypeScript, Pinia, `monaco-editor`, `xterm.js`, `portable-pty`, and SQLite, while keeping exact versions and crate boundaries conditional on prototype validation.

## Decisions

1. **Product Wedge — Engineering Control Plane + Fast Built-in Editor/Diff + External IDE Handoff:**
   - Focus `nostd` on project-centric control (workspaces, terminals, diffs, agents, SSH, GitHub, deployments) paired with a fast built-in Monaco editor/diff viewer for immediate reading, editing, and patch review.
   - Provide first-class one-click handoff (`Open in VS Code`, `Open in Zed` when installed) via safe argument arrays (`/usr/bin/open -a ...`) rather than building a VS Code extension host in MVP.

2. **Split Phase 0 into Phase 0A and Phase 0B:**
   - **Phase 0A (Current Gate):** Bootstrap `rockyru/nostd` (private personal repository, no GitHub org), build the minimal Tauri v2 + Vue 3 + Monaco + `portable-pty` + External IDE handoff slice, prove path/symlink and process-group security tests, and run Apple Silicon RSS/startup benchmarks against clean VS Code before expanding UI scope.
   - **Phase 0B (Post-Gate):** Execute focused OSS license audit (`zed`, `lapce`, `tabby`, `beszel`), `agy acp` v1 & PTY agent spikes + fake-agent harness, disposable Linux SSH host-key/metrics spike, sandbox GitHub read-only spike, and `.github/workflows/ci.yml`.

3. **Phase 0A Stack Pins:**
   - **Desktop/Backend:** Tauri v2, Rust stable, Tokio, `portable-pty`.
   - **Frontend:** Vue 3, TypeScript, Vite, Pinia, `pnpm`, `monaco-editor` (Vite-bundled workers, wrapped strictly in `shallowRef`/`markRaw`), `@xterm/xterm` + `@xterm/addon-fit`.
   - **Database (Deferred to Phase 1):** `rusqlite` (`bundled`, WAL mode) behind a Rust actor to avoid compile-time database connection requirements (`sqlx`) in local/CI builds.

4. **Crate & Bundle Naming Isolation:**
   - Use internal crate name `nostd-desktop` (library `nostd_desktop_lib`) and bundle identifier `io.github.rockyru.nostd`. Do not claim or publish the crates.io `nostd` package name.

## Consequences

- Phase 0A reaches a measurable Go/No-Go decision on `WKWebView` + Monaco overhead and PTY supervision before investing in SSH, GitHub, or AI adapters.
- Missing LSP and extension ecosystems are explicitly out of scope for Phase 0A and must be disclosed honestly when comparing memory baselines against full editors.
