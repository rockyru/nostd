# AGENTS.md — Repository Engineering Guidelines

Read [docs/MASTER_PLAN.md](docs/MASTER_PLAN.md) before making architectural or provider-related changes. Keep provider compliance research and long-form product requirements in `docs/MASTER_PLAN.md` rather than duplicating them here.

## Scope & Phase Discipline

- Follow the active phase gate in [docs/STATUS.md](docs/STATUS.md) and [docs/ROADMAP.md](docs/ROADMAP.md).
- Keep commits small, conventional, and free of credentials, personal/client data, or unredacted provider logs.
- Never run `git push --force`, destructive git resets on shared work, or deploy/publish actions without explicit owner approval.
- Never report unexecuted tests or benchmarks as passing.

## Commands

Run from repository root:

```bash
pnpm install
pnpm dev
pnpm build
pnpm typecheck
pnpm lint
pnpm test
pnpm test:e2e

cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml

pnpm tauri dev
pnpm tauri build --bundles app

pnpm ci:local            # every check in .github/workflows/ci.yml (also: frontend | rust)
```

Keep `scripts/ci_local.sh` in sync with `.github/workflows/ci.yml`.

If `cargo`/`rustc` is not on the default non-interactive `PATH`, invoke `/Users/rutherbergonia/.cargo/bin/cargo`.

## Architecture & Coding Rules

1. **Vue 3 + Monaco Reactivity Rule (CRITICAL):**
   - **Never** store Monaco `IStandaloneCodeEditor`, `IStandaloneDiffEditor`, or `ITextModel` instances (or `xterm.js` `Terminal` / `FitAddon` instances) inside Vue `ref()` or `reactive()`.
   - Always use `shallowRef` and/or `markRaw`, and explicitly dispose models/editors on tab close and unmount.

2. **Typed Scoped IPC Only:**
   - All Tauri commands must use explicit typed inputs/outputs and structured `AppError` responses.
   - **Never** add a generic `execute(command)` IPC command or expose arbitrary shell/filesystem plugins in `src-tauri/capabilities/`.

3. **Workspace Path Security:**
   - Every file read, directory listing, atomic write, and external-editor handoff target must be canonicalized and verified to stay within the opened workspace root. Reject `..` traversal, NUL bytes, and symlink escapes (including dangling symlinks for writes).
   - Atomic saves must write to a temporary file in the target's parent directory, `sync_all`, and rename.

4. **Subprocess & PTY Supervision:**
   - Never construct shell commands via string interpolation. Launch external programs (editors, shells, future git/ssh/agent tools) with explicit allowlists and argument arrays.
   - PTY sessions must terminate their entire child process group (`SIGTERM` -> bounded wait -> `SIGKILL` + `wait`) on session close and app exit, leaving zero orphaned processes.

5. **Security, CSP & Privacy:**
   - Keep `tauri.conf.json` CSP strict (`default-src 'self'`, Vite-bundled workers via `worker-src 'self' blob:`).
   - Do not persist raw secrets, tokens, or unredacted provider logs in SQLite, local storage, or log output.

6. **Crate & Naming Isolation:**
   - Do not use the crate name `nostd` (already taken on crates.io). Keep internal crate names prefixed (`nostd-desktop`, future `nostd-*`) and do not publish to any registry.
