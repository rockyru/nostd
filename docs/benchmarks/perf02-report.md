# PERF-02 Active-Workspace, Multi-Host SSH/SFTP & Agent Benchmark Report

- **Date:** 2026-11-27
- **Commit:** `d5df1e4` (benchmark harness run against rebuilt release bundle)
- **Hardware:** Apple Silicon `Mac17,9` (`arm64`), 24 GB RAM
- **OS:** macOS `27.0.1` (`BuildVersion: 26A434`)
- **Artifacts Measured:**
  - `nostd` (`v0.1.0`, `nostd.app` release bundle = `19.14 MiB` via `du -sk`, `19.13 MiB` Tauri bundler output)
  - `Visual Studio Code` (`v1.148.0`, `/Applications/Visual Studio Code.app/Contents/MacOS/Code`)
  - 3 concurrent disposable `alpine:3.21` OpenSSH + SFTP Docker containers
  - 1 and 2 concurrent [fake_acp_agent.mjs](../../fixtures/fake-agents/fake_acp_agent.mjs) processes (`--mode normal`)
- **Not Installed Locally (Not Measured):** `Zed.app`, `Antigravity.app`, `Cursor.app`
- **Raw Data:** [perf02-active-multihost.csv](perf02-active-multihost.csv) | [perf02-summary.json](perf02-summary.json) | **Script:** [../../scripts/benchmark_perf02.mjs](../../scripts/benchmark_perf02.mjs)

---

## Scenario 1: Active-Workspace `nostd.app` vs Clean Isolated VS Code (5 Runs)

Both editors opened `/Users/rutherbergonia/dev/nostd-dev` (`nostd` restored its persisted `lastWorkspacePath`, verified read-only via SQLite `app_settings` as `matchesRepoRoot: true` without mutating user state; VS Code launched with fresh isolated `--user-data-dir` and empty `--extensions-dir` targeting the repository root). Pre-existing `nostd-desktop`, WebKit XPC, and ancestor PIDs were recorded prior to each spawn so measurements and cleanup isolated only the benchmarked instance.

| Editor & Scenario | Processes | Total RSS Median | Total RSS Range (Min–Max) | Breakdown (Median) | Startup Indicator Median (Range) | Settled CPU% Median (Range) | Orphans After Quit |
|---|---|---|---|---|---|---|---|
| `nostd` `0.1.0` (`active-workspace`) | 2 app tree + 3 WebKit XPC | **543.83 MB** | 518.47–619.47 MB | App tree: **381.22 MB** (364.69–392.78 MB); WebKit XPC: **175.41 MB** (153.78–227.59 MB) | **203 ms** (202–281 ms) | **0.9%** (0.0–7.1%) | 0 / 5 runs |
| `vscode-clean` `1.148.0` (`active-workspace-clean-profile`) | 11 Electron/helper procs | **1690.61 MB** | 1670.31–1947.08 MB | All 11 procs summed (Renderer, GPU, Utility, ExtensionHost, built-in TS/JS services) | **199 ms** (197–460 ms) | **15.7%** (14.4–33.4%) | 0 / 5 runs |

- **Memory Ratio:** `nostd` active-workspace median combined RSS (**543.83 MB**) is **3.11× lower** than clean isolated VS Code (**1690.61 MB**) on the same repository, and settled CPU% is **0.9%** vs **15.7%**.
- **`/usr/bin/footprint` (`nostd-desktop` root process, Run 1):** **36 MB** physical footprint (`16384 bytes per page`: `22 MB` Malloc Small, `2463 KB` `__DATA_DIRTY`, `2224 KB` WebKit Malloc, `1691 KB` `__DATA`, `128 KB` SQLite).

---

## Scenario 2: 3 Simultaneous Disposable `alpine:3.21` OpenSSH/SFTP Containers (5 Concurrent Rounds)

Three `alpine:3.21` containers (`openssh-server` + `openssh-sftp-server`, ephemeral loopback ports `127.0.0.1:0:22`, throwaway Ed25519 key, pinned `known_hosts` with `StrictHostKeyChecking=yes`, `BatchMode=yes`, `ForwardAgent=no`, `ClearAllForwardings=yes`, `IdentitiesOnly=yes`) were polled concurrently across 5 rounds (15 SSH metrics polls + 15 SFTP `ls -la` listings total).

| Metric | Samples | Min | Median | p95 | Max | Success Rate |
|---|---:|---:|---:|---:|---:|---|
| Per-host SSH `/proc` metrics poll (`READONLY_METRICS_CMD` incl. 250 ms CPU-delta sleep) | 15 | 334.31 ms | **346.01 ms** | 359.39 ms | 359.39 ms | 15 / 15 |
| Per-host SFTP `ls -la "/home/nostd"` | 15 | 86.33 ms | **101.84 ms** | 110.11 ms | 110.11 ms | 15 / 15 |
| Per-host combined (SSH metrics + SFTP list) | 15 | 424.04 ms | **448.54 ms** | 461.23 ms | 461.23 ms | 15 / 15 |
| 3-host concurrent round wall-clock | 5 | 436.01 ms | **449.71 ms** | 461.36 ms | 461.36 ms | 5 / 5 |

- **Parallel Scaling:** Concurrent 3-host round wall-clock (**449.71 ms** median) tracks single-host combined latency (**448.54 ms** median) within 1.2 ms, showing clean non-blocking concurrency across all 3 hosts.
- **Container Footprint (`docker stats --no-stream`):** `2.617 MiB`, `2.621 MiB`, and `2.988 MiB` (`0.00%` CPU).
- **Cleanup Verification:** **0 leftover containers** (`docker ps -a --filter name=nostd-perf02` empty) and temporary SSH key/known_hosts directory removed in `finally`.

---

## Scenario 3: Concurrent Fake ACP Agent Processes (5 Runs Each)

Measured `node fixtures/fake-agents/fake_acp_agent.mjs --mode normal` spawning 1 process and 2 concurrent processes, performing a JSON-RPC 2.0 `initialize` handshake (`protocolVersion: 1`), sampling process RSS, and terminating cleanly via `SIGTERM`.

| Concurrency | Runs | Combined Agent RSS Median (Min–Max) | `initialize` Handshake Median (Min–Max, p95) | Orphans After Quit |
|---|---:|---|---|---|
| 1 agent (`concurrent-1-agent`) | 5 | **40.75 MB** (40.72–40.92 MB) | **24.50 ms** (22.94–25.80 ms, p95 25.80 ms) | 0 / 5 runs |
| 2 concurrent agents (`concurrent-2-agents`) | 5 | **81.50 MB** (81.39–81.58 MB) | **24.50 ms** (23.86–26.39 ms, p95 26.39 ms) | 0 / 5 runs |

- **Linear Scaling:** Combined RSS scales linearly (`40.75 MB` → `81.50 MB`) with zero handshake latency degradation (`24.50 ms` median at both 1 and 2 agents) and zero leaked processes.

---

## Caveats & Limitations

1. **RSS Double-Counting Shared Pages:** Summing RSS across multi-process trees (especially VS Code's 11 Electron/Chromium processes) counts shared libraries and mapped pages multiple times relative to unique physical memory footprint (`footprint`).
2. **Active Workspace vs Full Heavy IDE Session:** `nostd` restored its persisted `nostd-dev` workspace (including child helper process and WebKit XPC helpers, rising from `298.50 MB` idle in Phase 0A to `543.83 MB` active workspace — still well within the `500–850 MB` active target in [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 8). Live LLM provider CLI subprocesses (Claude, Codex, Antigravity) will add their own external process RSS on top of `nostd` when active.
3. **Docker Desktop VM Overhead on macOS:** Scenario 2 loopback SSH/SFTP latency includes Docker Desktop Linux VM port-forwarding overhead plus the intentional `sleep 0.25` (250 ms) CPU-delta interval inside `READONLY_METRICS_CMD`; pure SSH connect/exec overhead above the 250 ms sample window was ~96 ms median.
4. **Missing Competitors:** `Zed.app`, `Antigravity.app`, and `Cursor.app` were not installed locally and remain unmeasured.
