# Phase 8 Benchmarks & Remote Recovery Report

- **Machine:** Apple Silicon (`arm64`), macOS
- **Frontend Bundle Tuning (`vite.config.ts` `manualChunks`):**
  - App entry `index.js`: reduced from `3,822.63 kB` (`994.47 kB` gzip) to `118.52 kB` (`35.35 kB` gzip)
  - Split vendor chunks: `vue` (`75.25 kB` / `29.77 kB` gzip), `xterm` (`292.17 kB` / `72.85 kB` gzip), `monaco` (`3,331.67 kB` / `856.97 kB` gzip)
- **Resource Budgets (`src-tauri/src/runtime/mod.rs`):**
  - In-process `getrusage(RUSAGE_SELF)` RSS sampling (no subprocess overhead)
  - Default limits: `maxPtySessions = 8`, `maxAgentSessions = 4`, `warningRssMib = 600`, `maxRssMib = 1024`
  - Phase 0A baseline RSS comparison: `nostd.app` median `298.50 MB` vs VS Code `1827.53 MB`
- **Remote Disconnect & Recovery (`src-tauri/src/ssh/remote_edit.rs`):**
  - Verified `preserve_dirty_draft` when remote hash matches `baseHash` (zero unsaved work lost)
  - Verified `manual_diff_required` conflict flag when remote changed during disconnect
- **LSP & Local Browser Preview (`src-tauri/src/runtime/lsp.rs`):**
  - Path-safe discovery for `rust-analyzer`, `typescript-language-server`, `vue-language-server`, `intelephense`, `pyright-langserver`, `gopls`
  - Local preview URL validation restricted strictly to `http://localhost` and `http://127.0.0.1`
