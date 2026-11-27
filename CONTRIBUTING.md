# Contributing to `nostd`

Thank you for your interest in `nostd`! Before contributing, read [AGENTS.md](AGENTS.md), [docs/MASTER_PLAN.md](docs/MASTER_PLAN.md), and [docs/adr/0002-new-build-vs-fork-and-license.md](docs/adr/0002-new-build-vs-fork-and-license.md).

## Prerequisites

- **macOS Apple Silicon** (primary Phase 1–9 target)
- **Node.js 22** and **pnpm 11** (`corepack enable` or standalone `pnpm`)
- **Rust stable** (`rustfmt`, `clippy`)
- Xcode Command Line Tools (`xcode-select --install`) for Tauri v2 macOS builds

## Local Development

```bash
pnpm install --frozen-lockfile
pnpm dev          # Frontend Vite dev server
pnpm tauri dev    # Full desktop app with live reload
```

## Required Verification Before Opening a PR

Run all frontend, Rust, and SBOM checks from the repository root:

```bash
pnpm ci:local            # Mirrors every CI step (frontend + Rust + SBOM/license check)
pnpm test:e2e            # Playwright workbench E2E suite against mocked Tauri IPC
```

Or run individual checks separately:

```bash
pnpm typecheck
pnpm lint
pnpm test
pnpm build

cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets --locked -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml --locked

python3 scripts/generate_sbom.py --check
```

## Architecture & Compliance Rules

1. **Zero Copyleft Borrowing (`ADR 0002`):** Do not copy `GPL-3.0` or `AGPL-3.0` source code into `nostd`, and do not add dependencies with GPL/AGPL or unknown licenses.
2. **Vue 3 + Monaco / xterm Reactivity:** Never store Monaco editor/model instances or `xterm.js` `Terminal`/`FitAddon` instances in `ref()` or `reactive()`. Use `shallowRef` / `markRaw` and dispose cleanly on close/unmount.
3. **Typed Scoped IPC Only:** Never expose a generic shell execution command or unrestricted filesystem plugin.
4. **Canonical Workspace Containment & No Shell Interpolation:** All file/editor operations must validate canonical paths within the workspace root; all subprocesses must use explicit binary paths and argument arrays.
5. **No Secrets in Code or Fixtures:** Never commit tokens, private keys, `.env` files, or unredacted provider logs.

## Updating Dependencies

If you add or update dependencies in `package.json` / `pnpm-lock.yaml` or `src-tauri/Cargo.toml` / `Cargo.lock`, regenerate the CycloneDX SBOM:

```bash
python3 scripts/generate_sbom.py
```

## Licensing

By submitting a pull request, you agree that your contributions will be licensed under the [Apache License, Version 2.0](LICENSE).
