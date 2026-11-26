# nostd Execution Status

Source of truth for phase tickets, branches, test evidence, blockers, and next actions.

| Phase | Ticket | Owner | Branch | Acceptance Criteria | Test Evidence | Blocker | Next Action |
|---|---|---|---|---|---|---|---|
| 0A | BOOT-01 | rmbergonia / agent | `main` | Private `rockyru/nostd` initialized; charter, `AGENTS.md`, `CLAUDE.md`, `ROADMAP.md`, `STATUS.md`, ADR-0001 committed | Pending commit & `gh repo view` | None | Commit docs and create private `rockyru/nostd` |
| 0A | POC-03 | rmbergonia / agent | `main` | Tauri v2 + Vue 3 + Vite-bundled Monaco + diff toggle + External IDE handoff builds & boots on macOS `arm64` | Pending | None | Implement and build prototype |
| 0A | CORE-01 | rmbergonia / agent | `main` | Canonical workspace service, atomic save, large-file/binary guard, traversal & symlink escape tests | Pending | None | Implement `workspace` service & tests |
| 0A | CORE-02 | rmbergonia / agent | `main` | `portable-pty` + `xterm.js` terminal with resize, Ctrl+C interrupt, exit handling, process-group cleanup | Pending | None | Implement `terminal` supervisor & tests |
| 0A | POC-02 | rmbergonia / agent | `main` | Apple Silicon baseline benchmark (5 runs `nostd.app` vs clean VS Code) saved as raw CSV + report | Pending | Zed/Antigravity not installed locally | Run benchmark script after bundle build |
| 0B | OSS-01 | TBD | — | Focused license & architecture audit (`zed`, `lapce`, `tabby`, `beszel`) at pinned commits | Not started | Gated on Phase 0A Go/No-Go | Start after Phase 0A gate approval |
| 0B | POC-01 / AI-01..03 | TBD | — | `agy acp` v1 + PTY agent spikes + fake-agent harness + dated provider compliance ledger | Not started | Gated on Phase 0A; CLIs (`claude`, `codex`) not yet installed | Start after Phase 0A gate approval |
| 0B | SSH-01 / OBS-01 | TBD | — | Disposable Linux VM SSH host-key verification & bounded read-only `/proc` metrics spike | Not started | Gated on Phase 0A | Start after Phase 0A gate approval |
| 0B | GH-01 | TBD | — | Private sandbox GitHub read-only API spike (pagination, ETags/rate limit handling) | Not started | Gated on Phase 0A | Start after Phase 0A gate approval |
| 0B | CI-01 | TBD | — | `.github/workflows/ci.yml` with pinned action SHAs, frontend + Rust + macOS checks | Not started | Gated on Phase 0A | Start after Phase 0A gate approval |
