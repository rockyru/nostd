# nostd (`nostd.`)

**Beyond the standard.** An open-source, local-first, macOS-first engineering workspace unifying local editing, AI agent workflows, SSH/server operations, GitHub Actions, and deployment control under one project model.

> **Status:** Phase 0A (Architecture & Go/No-Go Prototype). Private development repository under `rockyru/nostd`.

## Product Wedge

`nostd` is positioned as an **Engineering Control Plane + Fast Built-in Monaco Editor/Diff Viewer + External IDE Handoff** (`Open in VS Code` / `Open in Zed`), rather than attempting to reimplement a full VS Code extension host on Day 1.

## Current Phase 0A Scope

- Tauri v2 + Rust backend + Vue 3 + TypeScript + Pinia + Vite workbench
- Workspace-scoped file explorer, atomic saves, and large-file/binary guards
- Built-in `monaco-editor` with Vite-bundled workers and inline/side-by-side diff view
- Supervised `portable-pty` + `xterm.js` interactive terminal with process-group cleanup
- Safe argument-array handoff to external editors (`Visual Studio Code`, `Zed` when installed)

## Prerequisites & Local Commands

- macOS Apple Silicon (`arm64`), Xcode Command Line Tools
- Rust stable (`rustc`, `cargo`, `rustup`)
- Node.js LTS (`v22+`) and `pnpm` (`11.x`)

```bash
pnpm install
pnpm typecheck
pnpm lint
pnpm test
pnpm build

cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml

pnpm tauri dev
pnpm tauri build --bundles app
```

## Documentation

- Master Specification: [docs/MASTER_PLAN.md](docs/MASTER_PLAN.md)
- Engineering Agent Rules: [AGENTS.md](AGENTS.md)
- Roadmap & Exit Gates: [docs/ROADMAP.md](docs/ROADMAP.md)
- Live Status Table: [docs/STATUS.md](docs/STATUS.md)
- Architecture Decision Records: [docs/adr/](docs/adr/)
- Benchmarks: [docs/benchmarks/](docs/benchmarks/)
