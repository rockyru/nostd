# Dependency License Inventory (Phase 0B / `OSS-01`)

- **Audit Date:** 2026-11-26
- **Target Core License (Proposed):** `Apache-2.0` for original `nostd` source files ([ADR 0002](../adr/0002-new-build-vs-fork-and-license.md)).

## 1. Rust / Cargo Dependencies (`src-tauri/Cargo.lock`)

Inspected via `cargo metadata --manifest-path src-tauri/Cargo.toml --format-version 1 --locked`:
- **Total external packages in graph:** 479 (updated for Phase 1 with `rusqlite` `bundled` + `notify` v7)
- **SC-07:** `sha2` 0.10.9 (`MIT OR Apache-2.0`) became a direct dependency for context-index content hashes. It was already in `Cargo.lock` transitively, so the package graph and `sbom.cdx.json` are unchanged (`generate_sbom.py --check`: 515 components, 0 disallowed/unknown).
- **RC-1 (ADR 0004):** direct dependencies `axum` 0.8.9 (`MIT`), `qrcode` 0.14.1 (`MIT OR Apache-2.0`) and `getrandom` 0.3 (`MIT OR Apache-2.0`, already in the graph); tokio gains the `net` feature. `sbom.cdx.json` regenerated (`generate_sbom.py --check`: 524 components, 0 disallowed/unknown).
- **Unknown / missing SPDX expressions:** **0**
- **GPL / AGPL / SSPL crates:** **0**
- **Distribution by SPDX expression:**
  - Dual-licensed permissive (`MIT OR Apache-2.0`, `Apache-2.0 OR MIT`, `MIT/Apache-2.0`, `Apache-2.0/MIT`, `Apache-2.0 AND MIT`, `Apache-2.0 / MIT`, `0BSD OR MIT OR Apache-2.0`, `Unlicense OR MIT`, `Zlib OR Apache-2.0 OR MIT`, `Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT`, etc.): majority of graph (~330+ crates)
  - `MIT`: 115
  - `Unicode-3.0`: 18 (`icu_*` crates)
  - `MPL-2.0`: 7 (`cssparser@0.37.0`, `cssparser@0.38.0`, `cssparser-macros@0.7.1`, `dtoa-short@0.3.5`, `option-ext@0.2.0`, `selectors@0.38.0`, `selectors@0.41.0`) — transitive dependencies of Tauri / `dirs` / `html5ever`
  - `BSD-3-Clause` / `BSD-2-Clause` / `Zlib` / `ISC` / `CC0-1.0` / `Apache-2.0`: 10
  - `MIT OR Apache-2.0 OR LGPL-2.1-or-later`: 2 (`rfd` transitive GTK/Linux bits; elect `MIT OR Apache-2.0` and macOS does not use GTK)

**Compliance Note (`MPL-2.0`):** `MPL-2.0` is weak file-level copyleft and compatible with distributing an `Apache-2.0` binary/application provided source notices for unmodified `MPL-2.0` crates (and any modifications to `.rs` files within those crates, if ever made) are preserved in `NOTICE` and release SBOM at Phase 9.

## 2. Frontend / npm Direct Dependencies (`package.json` + `node_modules`)

- **Runtime dependencies (7):**
  - `@tauri-apps/api` (`2.12.5`): `Apache-2.0 OR MIT`
  - `@tauri-apps/plugin-dialog` (`2.8.4`): `MIT OR Apache-2.0`
  - `@xterm/addon-fit` (`0.10.0`): `MIT`
  - `@xterm/xterm` (`5.5.0`): `MIT`
  - `monaco-editor` (`0.52.2`): `MIT`
  - `pinia` (`3.0.4`): `MIT`
  - `vue` (`3.5.46`): `MIT`
- **Dev dependencies (13):** All `MIT` (`vite`, `vitest`, `vue-tsc`, `eslint`, `eslint-plugin-vue`, `@eslint/js`, `@vitejs/plugin-vue`, `@vue/test-utils`, `typescript-eslint`, `globals`, `happy-dom`), `Apache-2.0` (`typescript`), or `Apache-2.0 OR MIT` (`@tauri-apps/cli`).

## 3. Release-Gate Follow-Up (Phase 9)

- Generate automated SBOM + `cargo-about` / `pnpm licenses` verification inside the release workflow before public binary distribution, and add root `LICENSE` + `NOTICE`.
