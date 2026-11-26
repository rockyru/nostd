# ADR 0002: New Permissive Tauri Build vs. Editor Fork and License Strategy

- **Status:** Accepted (Phase 0 Exit Architecture Decision)
- **Date:** 2026-11-26
- **Supersedes / Extends:** [ADR 0001](0001-control-plane-wedge-and-phase-0-split.md)

## Context

`nostd` must decide at Phase 0 whether to:
1. Build a **new Tauri v2 + Vue 3 + Monaco + Rust desktop workbench** with external IDE handoff (`Open in VS Code / Zed`).
2. Fork **`zed-industries/zed`** (`a3ce8d5e88e35697b2ba1cf9cb3c6816089b8281`).
3. Fork **`lapce/lapce`** (`9e8317c84e9540ac0b09689dd9f9d4fafe44ac00`).

Empirical evidence gathered in Phases 0A and 0B:
- **Phase 0A Benchmark (`nostd.app` v0.1.0 on Apple Silicon 24 GB):** `298.50 MB` median combined RSS (`247.86–305.23 MB` across 1 app process + 3 WebKit XPC helpers), `28 MB` `nostd-desktop` physical `footprint`, `13.14 MiB` macOS `.app` bundle, `0` leaked processes on quit, compared against `1827.53 MB` median RSS for clean `Visual Studio Code` `1.147.0` opening the sample fixture (with feature-parity caveats documented).
- **License Audit (`OSS-01`):**
  - `zed-industries/zed` licenses editor source primarily under `GPL-3.0-or-later` (`LICENSE-GPL`), which is incompatible with keeping `nostd`'s own integrated workbench core `Apache-2.0`.
  - `lapce/lapce` is `Apache-2.0`, but couples tightly to its custom Rust Floem UI toolkit, making rapid DevOps/GitHub/deployment UI iteration, rich diff views, and browser/xterm integration substantially heavier to build and maintain than Vue 3 + Monaco + `xterm.js`.
  - Our current `src-tauri` Cargo graph (450 crates) and 20 direct npm dependencies contain **0 GPL/AGPL** packages and **0 unknown** licenses.

## Decision

1. **Proceed with a New Tauri v2 + Rust + Vue 3 + Monaco Build** paired with one-click External IDE Handoff (`Open in VS Code / Zed`). Do **not** fork Zed or Lapce.
2. **Adopt `Apache-2.0` for original `nostd` code** (applied cleanly at the Phase 9 public-release gate alongside `LICENSE`, `NOTICE` covering `MPL-2.0` / MIT / Apache attributions, and automated SBOM generation).
3. **Zero Copyleft Borrowing Rule:** Never copy `GPL-3.0` or `AGPL-3.0` source code into `nostd`. Interact with external editors and provider CLIs strictly through public OS handoff (`/usr/bin/open`) or documented CLI/stdio protocols (`ACP`, OpenSSH, `gh`).

## Consequences

- Preserves full architectural control over security boundaries (typed scoped IPC, strict CSP, agent/SSH supervision, zero generic `execute` IPC).
- Keeps UI velocity high for Phase 1–5 control-plane panels (SSH, Linux telemetry, GitHub Actions, deployment approvals) while still meeting the sub-400 MB idle memory budget on Apple Silicon.
- Requires ongoing active-workspace benchmarking (Phase 1 / Phase 8 `PERF-02`) to confirm memory stays disciplined as Monaco workers, LSP, and PTY sessions scale.
