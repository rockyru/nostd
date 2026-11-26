# Phase 0A Apple Silicon Baseline Report

- **Date:** 2026-11-26
- **Commit:** `6341bb7` (baseline commit before benchmark files committed)
- **Hardware:** Apple Silicon (`arm64`), 24 GB RAM (`hw.memsize = 25769803776` bytes)
- **OS & Toolchain:** macOS `27.0.1` (`BuildVersion: 26A434`), Xcode `/Applications/Xcode.app/Contents/Developer`, `rustc 1.100.0` (`0ef1bc386 2026-11-09`), `cargo 1.100.0`, `node v22.23.4`, `pnpm 11.17.0`
- **Artifacts Measured:**
  - `nostd` (`v0.1.0`, `nostd.app` release bundle = `13.14 MiB` / `13M` `du -sh`)
  - `Visual Studio Code` (`v1.147.0`, `/Applications/Visual Studio Code.app/Contents/MacOS/Code`)
- **Not Installed Locally (Not Measured):** `Zed.app`, `Antigravity.app`, `Cursor.app`
- **Raw Data:** [phase0a-baseline.csv](phase0a-baseline.csv) | **Script:** [../../scripts/benchmark_phase0a.mjs](../../scripts/benchmark_phase0a.mjs)

---

## Methodology

Each editor was launched cleanly **5 repetitions**:
1. **`nostd` (`idle-launch`):** Spawned `nostd.app/Contents/MacOS/nostd-desktop` directly. Pre-launch snapshot recorded existing `com.apple.WebKit.*` XPC PIDs so newly spawned WebKit XPC helper processes (`ppid=1` on macOS) were attributed to `nostd` rather than omitted. Waited 4.5s for settle, sampled `/bin/ps -axo pid=,ppid=,rss=,pcpu=,args=`, sent `SIGTERM` (escalating to `SIGKILL` only if needed), waited 1.5s, and checked for surviving processes.
2. **`vscode-clean` (`clean-profile-fixture`):** Spawned `Code --new-window --disable-workspace-trust --skip-release-notes --skip-welcome` with fresh temporary `--user-data-dir` and empty `--extensions-dir` pointing at [../../fixtures/sample-workspace](../../fixtures/sample-workspace) (no third-party extensions). Waited 4.5s for settle, sampled all descendant and `--user-data-dir`-tagged processes, terminated tree, deleted temp profile, and checked for surviving processes.
3. **`footprint` Check:** Ran `/usr/bin/footprint -p <pid>` on `nostd-desktop` during Run 1 (succeeded without `sudo`).

---

## Summary Results (5 Runs)

| Editor & Scenario | Processes | Total RSS Median | Total RSS Range | Main / Subprocess Breakdown (Median) | Startup Indicator Median (Range) | Idle CPU% | Orphans After Quit |
|---|---|---|---|---|---|---|---|
| `nostd` `0.1.0` (`idle-launch`) | 1 app + 3 WebKit XPC | **298.50 MB** | 247.86–305.23 MB | `nostd-desktop`: **106.72 MB** (94.13–113.73 MB); WebKit XPC: **185.66 MB** (153.73–191.78 MB) | **231 ms** (209–1539 ms) | 0.0% | 0 / 5 runs |
| `vscode-clean` `1.147.0` (`clean-profile-fixture`) | 11 Electron/helper procs | **1827.53 MB** | 1662.84–1997.86 MB | All 11 procs summed (Renderer, GPU, Utility, ExtensionHost, built-in TS/JS services) | **211 ms** (206–484 ms) | 8.3–30.3% | 0 / 5 runs |

- **`footprint` (`nostd-desktop` root process, Run 1):** `28 MB` physical footprint (`16384 bytes per page`; `14 MB` Malloc Small, `17 MB` clean mapped file). Note that WebKit XPC helpers run in separate processes (`com.apple.WebKit.*`) accounting for the ~154–192 MB RSS web layer.

---

## Caveats & Limitations (Must Be Disclosed)

1. **RSS Double-Counting Shared Pages:** Summing RSS across a multi-process Electron tree (`vscode-clean`, 11 processes) counts shared Electron/Chromium libraries and mapped regions multiple times, inflating total RSS relative to unique physical memory footprint (`footprint`).
2. **Feature Parity Gap:** `nostd` Phase 0A was measured at `idle-launch` with no open workspace folder, no active LSP language server, no PTY spawned, and no extension host, whereas `vscode-clean` opened `fixtures/sample-workspace` with built-in VS Code extensions and workspace indexing active. `nostd` memory will rise once workspace tabs, Monaco workers, LSP, and PTY shells are active.
3. **Startup Metric Definition:** `startup_ms` measures process spawn until helper child processes appear in `ps` (`com.apple.WebKit.*` for `nostd`; >=3 child processes for Electron), NOT internal JS first-paint or editor-ready DOM instrumentation. Run 1 (`1539 ms` for `nostd`, `484 ms` for VS Code) reflects cold launch cache; Runs 2–5 (`209–246 ms`) reflect warm launches.
4. **Missing Competitors:** `Zed.app`, `Antigravity.app`, and `Cursor.app` were not installed on this machine, so native Rust editor comparison (Zed) is deferred.

---

## Phase 0A Go/No-Go Assessment

- **Runtime Memory & Bundle Size:** **PASS / GO for Phase 0B.** At `298.50 MB` median combined RSS (including all 3 `WKWebView` XPC processes) and `13.14 MiB` `.app` bundle size, Tauri v2 + `WKWebView` + Rust stays well within the `250–400 MB` idle budget proposed in [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 8, with zero leaked processes on shutdown across all runs.
- **Next Measurement Needed (Phase 1 / PERF-02):** Measure active `nostd` workload (open medium Vue/Laravel fixture, active Monaco TypeScript worker, active PTY shell, active `ripgrep`/LSP) and compare against installed Zed using the same `footprint` + RSS protocol.
