# nostd Implementation Roadmap

Per owner-approved split of Phase 0 ([ADR 0001](adr/0001-control-plane-wedge-and-phase-0-split.md)), execution follows Phases 0A, 0B, and 1–9 from [MASTER_PLAN.md](MASTER_PLAN.md) Section 9.

| Phase | Deliverable | Exit Gate |
|---|---|---|
| 0A | Private repo bootstrap, `nostd-desktop` Tauri v2 + Vue 3 + Monaco + `portable-pty` + External IDE handoff prototype, security/cleanup tests, Apple Silicon baseline benchmarks | Prototype builds and runs on macOS `arm64`; traversal/symlink/PTY cleanup tests pass; raw RSS & startup benchmarks recorded; Go/No-Go approved |
| 0B | Focused 4-repo OSS license audit (`zed`, `lapce`, `tabby`, `beszel`), `agy acp` v1 + PTY agent spikes + fake-agent harness, disposable Linux SSH host-key/metrics spike, sandbox GitHub read-only spike, `.github/workflows/ci.yml` | License & compliance ADRs written; SSH host-key & redaction checks pass against disposable VM; sandbox GitHub spike handles pagination/rate limits; CI green |
| 1 | Project registry (`rusqlite`), multi-tab editor recovery, PTY sessions, basic Git status/diff/worktrees, local settings | Real Vue/Laravel repo opens, edits, and saves; zero orphaned processes; zero arbitrary privileged IPC |
| 2 | SSH profiles, verified hosts, SFTP, remote terminal, and read-only Linux health dashboard | Disposable Ubuntu VM tests, interrupted transfer recovery, credential redaction, no implicit privilege elevation |
| 3 | GitHub integration, repository and PR views, Actions read-only run/log views | Private test repo with minimal permissions, pagination, cancellation, rate-limit handling, revoked-token recovery |
| 4 | AI integration: interactive Claude terminal, eligible Codex, Antigravity ACP, approval controls | Actual account and billing tests; denied actions honored; unsupported providers explicitly disabled |
| 5 | CI/CD and environments, dispatch/rerun, deployment history, health and rollback controls | Sandbox staging deploy, protected environment checks, explicit production approval, tested rollback runbook |
| 6 | Advanced infrastructure: systemd, Nginx, SSL, Docker, cron, database, and firewall tools | Read-only defaults, operation-specific permissions, backups, and destructive-action tests |
| 7 | User-directed AI diagnostics, sanitized log attachments, proposed fixes | No secret exposure, no automatic privileged actions, human-reviewed diffs and pipeline execution |
| 8 | LSP, remote development, browser tooling, resource budgets, and performance tuning | Comparable benchmarks and remote disconnect/recovery tests; no unsaved work lost |
| 9 | Open-source distribution, signed macOS builds, contributor docs, extension design | License inventory, SBOM, security policy, signed releases; other OSes after stability |
| W1–W12 | Multi-repository workspaces (MASTER_PLAN §21) | Implemented; see STATUS |
| SC-00–SC-18 | Specification and Context Engines (MASTER_PLAN §22, [audit](architecture/sdd-ce-00-audit.md), [ADR 0003](adr/0003-spec-and-context-engines-foundation.md)) | Per-slice acceptance criteria in the audit §4; Direct mode unchanged; no SDD bypass of approvals; no unverified requirement shown as passed |
| RC-1–RC-4 | Remote session control from a phone ([ADR 0004](adr/0004-remote-session-control.md)) | RC-1 read-only PWA over loopback + `tailscale serve`; RC-2 control scope; RC-3 Web Push; RC-4 optional relay (own ADR) |
