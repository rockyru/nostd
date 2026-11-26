# OSS Reference Repository Audit (Phase 0B / `OSS-01`)

- **Inspection Date:** 2026-11-26
- **Policy:** Reference architecture and documented open protocols (`ACP`, OpenSSH, GitHub REST API) only. **Zero source files copied** from copyleft (`GPL`/`AGPL`) repositories.

| Repository | Inspected Branch & Commit SHA | Last Commit Date | License (Verified at Repo Root) | Architecture & Strengths | Reuse & Licensing Constraint for `nostd` |
|---|---|---|---|---|---|
| [`zed-industries/zed`](https://github.com/zed-industries/zed) | `main` @ `a3ce8d5e88e35697b2ba1cf9cb3c6816089b8281` | 2026-11-26T00:21:02Z | Multi-license (`LICENSE-GPL` `GPL-3.0-or-later` for editor; `LICENSE-APACHE` `Apache-2.0` for marked components such as GPUI) | Native Rust GPU-accelerated editor, fast workspace indexing, native external-agent ACP UX | **Do NOT copy `GPL-3.0-or-later` editor code** into an Apache-2.0 `nostd` core. Reuse only public ACP protocol concepts and support `"Open in Zed"` handoff via `/usr/bin/open`. |
| [`lapce/lapce`](https://github.com/lapce/lapce) | `master` @ `9e8317c84e9540ac0b09689dd9f9d4fafe44ac00` | 2026-11-18T13:40:26Z | `Apache-2.0` | Native Rust workbench (`lapce-app`) + remote proxy (`lapce-proxy`) separation | Permissive `Apache-2.0`; useful architectural reference for future Phase 8 remote proxy separation without adopting its custom Floem UI stack over Vue/Monaco. |
| [`Eugeny/tabby`](https://github.com/Eugeny/tabby) | `master` @ `dc72f059410a5dd51bfd9ca40242abc9d04579ec` | 2026-11-24T00:45:48Z | `MIT` | Mature TypeScript/Electron terminal, SSH profile UX, SFTP drawer | Permissive `MIT` UX reference for SSH profile ergonomics and terminal ergonomics; do not import Electron runtime or unvetted plugins. |
| [`henrygd/beszel`](https://github.com/henrygd/beszel) | `main` @ `9305992e7c1fde03942f1a7992c61a6011b5e812` | 2026-11-23T20:37:34Z | `MIT` (`LICENSE` verified) | Lightweight server resource monitoring hub/agent design (`/proc`, disk/memory clarity, low footprint) | Permissive `MIT`; strong metric-model reference (`MemAvailable`, virtual mount filtering, bounded polling) while keeping `nostd` Phase 0B–2 strictly agentless over SSH. |

## Deferred Candidate References

The remaining candidates listed in [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 19 (`athas`, `rainy-aether`, `goddard`, `bibcode`, `padu`, `pandacodeCLI`, `coolify`, `dokploy`, `lazygit`, `lazydocker`, `cli`) were scoped out of Phase 0B by owner decision ([ADR 0001](../adr/0001-control-plane-wedge-and-phase-0-split.md)) and remain **uninspected — zero code borrowed**.
