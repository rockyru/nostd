# nostd (`nostd.`)

**Beyond the standard.** An open-source, Apache-2.0, local-first engineering workspace unifying code editing, multi-provider AI coding agents, GitHub workflows, and SSH/server operations under a single lightweight desktop workbench.

> **Source-Only Open Source:** `nostd` is published strictly as source code — no pre-built binaries, no mandatory vendor account, and no telemetry. Clone the repository and build locally on your Mac (`pnpm tauri build --bundles app`) with automatic ad-hoc signing (`codesign -s -`) and zero Gatekeeper quarantine.

## Quick start

```bash
git clone https://github.com/rockyru/nostd.git && cd nostd
pnpm install --frozen-lockfile
pnpm tauri dev          # run the desktop app with hot reload
```

Then read the **[User Guide](docs/USER_GUIDE.md)** for a tour of the Editor, Agents and Ops modes, providers, specs, the context index, workspaces and `nostd.yaml`.

> **Project status:** pre-1.0, macOS Apple Silicon first. Windows and Linux are experimental. See [Known limitations](docs/USER_GUIDE.md#known-limitations).

---

## Core Capabilities

### 1. Fast Editor & Local Workbench
- **Canonical Workspace Isolation:** Path canonicalization inside the opened project root (rejects `..` traversal, NUL bytes, and symlink escapes), atomic saves (`temp` + `sync_all` + `rename`), SQLite (`rusqlite`) dirty-buffer recovery, and large-file/binary guards.
- **Monaco + Split & Diff Views:** Vite-bundled `monaco-editor` with inline/side-by-side diff toggle, split editor (`⌘\`), Command Palette (`⌘K` / `⌘⇧P`), workspace search, localhost preview with viewport/error capture, `nostd.yaml` project config, and safe argument-array handoff to Visual Studio Code or Zed.
- **Stdio LSP Integration:** Language server discovery and live diagnostics, completions, and hover without embedding heavy runtimes.
- **Supervised PTY Terminals:** Multi-tab `portable-pty` + `xterm.js` terminal drawer (`⌃\``) with WCAG-tuned light/dark ANSI palettes and full child process-group teardown (`SIGTERM` → bounded wait → `SIGKILL` + `wait`) leaving zero orphan processes.

### 2. Multi-Provider AI Agents (Zero Silent Fallback)
- **Official CLIs & Subscriptions (BYO Existing Plans):**
  - **Anthropic Claude:** Runs the unmodified official `claude` CLI (`stream-json` prompt mode & interactive PTY) using your local CLI authentication.
  - **OpenAI Codex:** Integrates `codex` CLI and official `codex app-server` (personal local use via Codex-managed ChatGPT auth; see [docs/compliance/provider-ledger.md](docs/compliance/provider-ledger.md) §5 for Sign in with ChatGPT [SIWC] scope before any binary distribution).
  - **Google Antigravity:** Genuine interactive ACP v1 client over `agy acp --stdio`.
- **Local & Opt-In Metered APIs:**
  - **Ollama (`local`):** Loopback-only HTTP inference (`127.0.0.1` / `localhost` / `[::1]`, default `http://127.0.0.1:11434`, `GET /api/tags`, `POST /api/chat` NDJSON streaming).
  - **OpenRouter / OpenAI API / Anthropic API:** Explicitly opt-in metered `API` providers configured in **Settings → AI Providers**, storing credentials solely in OS Keychain (`keyring`) or process environment variables — never in SQLite, `localStorage`, or workspace files.
- **Safety & Ergonomics:** Interactive Ask / Auto-allow approval gates (`⌘↵` / `⇧⌘↵`), inline tool diffs and question cards, mid-turn Stop cancellation preserving queues, per-session Git worktree isolation, virtualized timeline, and zero silent fallback from subscriptions to metered APIs.
- **Default Same-Provider Workflow & Token Optimization:** Enabled by default (`Balanced` preset) — prefers Antigravity Orchestrator models, hints Claude Code to delegate read-heavy exploration to lightweight subagents (`--append-system-prompt`), scales Claude & Codex `Auto` reasoning effort by prompt complexity, trims Ollama/API HTTP history windows with concise engineering prompts, and surfaces `/compact` hints before context fills up. Configurable globally in **Settings → AI Workflow**, per-repository via `nostd.yaml` (`agent_workflow:`), or at source defaults in [src-tauri/src/agents/workflow.rs](src-tauri/src/agents/workflow.rs) and [src/utils/agentWorkflow.ts](src/utils/agentWorkflow.ts).

### 3. Git, GitHub & Infrastructure Operations
- **Source Control & Worktrees:** Filled branch/dirty/ahead-behind chips, inline diffs, and branch/worktree management without implicit commits or pushes.
- **Unified Operations Sidebar (`gh` + SSH + Diagnostics):**
  - **GitHub:** Repository slug binding, ETag `304`-cached PR & Actions browsing, bounded/redacted job logs, `nostd/pr-<n>` review worktrees, and explicit `production`-gated workflow dispatch/rerun/rollback controls.
  - **SSH / SFTP & Server Ops:** Host-key verification and MITM change detection via `known_hosts`, atomic `/usr/bin/sftp` transfers, remote PTY tabs, bounded `/proc` Linux health metrics, and guarded read-only/audited systemd, Nginx, SSL, Docker, cron, and UFW inspection with backups and SQLite audit logs.
  - **Sanitized AI Diagnostics:** Strips tokens, PEM private keys, and credential URLs before attaching infrastructure or CI logs to agent prompts; flags privileged commands and diffs for human review.

### 4. Workspaces, Specs & Context
- **Multi-repository workspaces:** group repositories with ordering and dependencies, run one task across them in dependency order, view cross-repo GitHub status, plan coordinated releases, and import/export `.nostd/workspace.json`.
- **Optional spec-driven workflow:** specs with `REQ`/`AC` ids, revision-bound plan and spec approvals, workflow modes and gates, validation evidence and requirement coverage, and read-only Spec Kit import. See [docs/specs/README.md](docs/specs/README.md).
- **Local context index:** opt-in per-repository FTS5 index with budgeted, secret-guarded context packages, approved engineering memory, plus a read-only `nostd-context` CLI and stdio MCP server. See [docs/context/README.md](docs/context/README.md).

---

## Measured Apple Silicon Footprint (`PERF-02`)

Measured on Apple Silicon (`Mac17,9`, `arm64`, 24 GB RAM, macOS `27.0.1`) opening this repository against clean isolated Visual Studio Code (`1.148.0`, clean `--user-data-dir` and empty `--extensions-dir`):

| Metric | `nostd` (`v0.1.0`) | Clean VS Code (`1.148.0`) | Notes |
|---|---|---|---|
| **Active-workspace RSS (median)** | **543.83 MB** (518.47–619.47 MB) | **1690.61 MB** (1670.31–1947.08 MB) | **3.11× lower** combined RSS across app + WebKit XPC helpers |
| **Root Process Footprint** | **36 MB** | — | Measured via `/usr/bin/footprint` |
| **Startup Readiness (median)** | **203 ms** | **199 ms** | Process launch to app startup readiness |
| **Settled CPU (median)** | **0.9%** | **15.7%** | Idle after workspace load |
| **Release `.app` Bundle Size** | **19.14 MiB** | — | `pnpm tauri build --bundles app` |

See [docs/benchmarks/perf02-report.md](docs/benchmarks/perf02-report.md) for raw CSV/JSON data, 3-host concurrent Alpine SSH/SFTP timings (`15/15` polls), and concurrent fake-agent scaling (`0` orphan processes).

---

## Build from Source

### Prerequisites (macOS Apple Silicon — Primary Target)
- macOS (`arm64`) with Xcode Command Line Tools (`xcode-select --install`)
- [Rust stable](https://rustup.rs/) (`rustfmt`, `clippy`)
- Node.js `v22+` and `pnpm` (`11.x`)

Optional runtime tools detected automatically when installed on `PATH`: `git`, `gh`, `ssh`, `sftp`, `rg`, `claude`, `codex`, `agy`, and local `ollama`.

### Clone, Run & Install

```bash
git clone https://github.com/rockyru/nostd.git
cd nostd
pnpm install --frozen-lockfile

# Development mode (hot-reload frontend + Tauri Rust backend)
pnpm tauri dev

# Build release nostd.app locally (automatically ad-hoc signed by Xcode/Rust)
pnpm tauri build --bundles app

# Install to Applications
cp -R src-tauri/target/release/bundle/macos/nostd.app /Applications/
```

**Optional BYO Code Signing:** Local builds do not require an Apple Developer certificate. If you prefer persistent macOS Keychain ACLs across rebuilds or need internal distribution on your own Macs, export `APPLE_SIGNING_IDENTITY` (and related notarization variables supported by Tauri v2) when running `pnpm tauri build`.

### Windows (Experimental, Untested)

Windows 10/11 x64 builds from source with the MSVC Rust toolchain, Node.js 22+, pnpm and Git for Windows:

```powershell
git clone https://github.com/rockyru/nostd.git
cd nostd
pnpm install --frozen-lockfile
pnpm tauri dev                       # run in development mode
pnpm tauri build --bundles nsis      # or build an unsigned installer
```

See **[docs/WINDOWS.md](docs/WINDOWS.md)** for full prerequisites, agent CLI setup, what to test, and troubleshooting.

### Cross-Platform Support (Experimental)
OS abstractions live in [src-tauri/src/platform.rs](src-tauri/src/platform.rs) alongside manual-dispatch Linux (`ubuntu-24.04`) and Windows (`windows-latest`) checks in [.github/workflows/cross-platform.yml](.github/workflows/cross-platform.yml). macOS `arm64` remains the primary supported desktop target.

---

## Verification & Quality Checks

```bash
pnpm ci:local      # Runs install, typecheck, lint, Vitest, Vite build, cargo fmt, clippy, cargo test, and SBOM check
pnpm test:e2e      # Playwright workbench E2E suite against mocked Tauri IPC
```

Tag releases (`v*` in [.github/workflows/release.yml](.github/workflows/release.yml)) verify manifest versions, tests, and the CycloneDX SBOM, drafting source compliance artifacts (`LICENSE`, `NOTICE`, `docs/compliance/sbom.cdx.json`, and `SHA256SUMS.txt`) without publishing unsigned binaries.

---

## Documentation, Compliance & License

- **[User Guide](docs/USER_GUIDE.md)**
- [Engineering Guidelines](AGENTS.md) & [Contributing Guide](CONTRIBUTING.md)
- [Security Policy](SECURITY.md) & [Source-Release Readiness Audit](docs/compliance/source-release-audit.md)
- [Master Specification](docs/MASTER_PLAN.md), [Roadmap](docs/ROADMAP.md) & [Execution Status](docs/STATUS.md)
- [Provider Compliance Ledger](docs/compliance/provider-ledger.md) & [Architecture Decisions](docs/adr/)
- [CycloneDX SBOM](docs/compliance/sbom.cdx.json) & [Third-Party Licenses](docs/compliance/dependency-licenses.md)
- [Benchmarks](docs/benchmarks/)

Original code is licensed under the [Apache License, Version 2.0](LICENSE) with third-party attributions documented in [NOTICE](NOTICE).
