# nostd Execution Status

Source of truth for phase tickets, branches, test evidence, blockers, and next actions.

| Phase | Ticket | Owner | Branch | Acceptance Criteria | Test Evidence | Blocker | Next Action |
|---|---|---|---|---|---|---|---|
| 0A | BOOT-01 | rmbergonia / agent | `main` | Private `rockyru/nostd` initialized; charter, `AGENTS.md`, `CLAUDE.md`, `ROADMAP.md`, `STATUS.md`, ADR-0001 committed | Commit `6341bb7` pushed to `https://github.com/rockyru/nostd` (`PRIVATE`); 6 labels created | None | Done |
| 0A | POC-03 | rmbergonia / agent | `main` | Tauri v2 + Vue 3 + Vite-bundled Monaco + diff toggle + External IDE handoff builds & boots on macOS `arm64` | `pnpm typecheck`, `pnpm lint`, `pnpm test` (2/2), `pnpm build`, `pnpm tauri build --bundles app` (`nostd.app` 13.14 MiB) passed | None | Owner manual GUI check (`nostd.app`) recommended before Phase 0B |
| 0A | CORE-01 | rmbergonia / agent | `main` | Canonical workspace service, atomic save, large-file/binary guard, traversal & symlink escape tests | `cargo test` (4 workspace security/I/O tests passed), `cargo clippy -- -D warnings`, `cargo fmt --check` | None | Done for Phase 0A; expand watch/recovery in Phase 1 |
| 0A | CORE-02 | rmbergonia / agent | `main` | `portable-pty` + `xterm.js` terminal with resize, Ctrl+C interrupt, exit handling, process-group cleanup | `cargo test` (`spawns_writes_resizes_interrupts_and_cleans_up_pid` passed; verified PID dead on `close`) | None | Done for Phase 0A; multi-session tabs in Phase 1 |
| 0A | POC-02 | rmbergonia / agent | `main` | Apple Silicon baseline benchmark (5 runs `nostd.app` vs clean VS Code) saved as raw CSV + report | [phase0a-baseline.csv](benchmarks/phase0a-baseline.csv) & [phase0a-report.md](benchmarks/phase0a-report.md): `nostd` 298.50 MB median RSS (247.86–305.23 MB), VS Code 1827.53 MB median RSS, 0 orphans | Zed/Antigravity not installed locally | Gate passed for Phase 0B; add active-workspace & Zed runs later |
| 0B | OSS-01 | TBD | — | Focused license & architecture audit (`zed`, `lapce`, `tabby`, `beszel`) at pinned commits | Not started | Gated on Phase 0A Go/No-Go | Start after owner Go/No-Go sign-off |
| 0B | POC-01 / AI-01..03 | TBD | — | `agy acp` v1 + PTY agent spikes + fake-agent harness + dated provider compliance ledger | Not started | Gated on Phase 0A; `claude`/`codex` CLIs absent locally (`agy` present) | Start after owner Go/No-Go sign-off |
| 0B | SSH-01 / OBS-01 | TBD | — | Disposable Linux VM SSH host-key verification & bounded read-only `/proc` metrics spike | Not started | Gated on Phase 0A | Start after owner Go/No-Go sign-off |
| 0B | GH-01 | TBD | — | Private sandbox GitHub read-only API spike (pagination, ETags/rate limit handling) | Not started | Gated on Phase 0A | Start after owner Go/No-Go sign-off |
| 0B | CI-01 | TBD | — | `.github/workflows/ci.yml` with pinned action SHAs, frontend + Rust + macOS checks | Not started | Gated on Phase 0A | Start after owner Go/No-Go sign-off |
