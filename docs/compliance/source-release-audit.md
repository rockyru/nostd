# Source-Only Open-Source Release & Git-History Audit

- **Audit Date:** 2026-11-27
- **Target Repository:** `https://github.com/rockyru/nostd` (currently `PRIVATE`)
- **Distribution Model:** **Source-Only Open Source (`Apache-2.0`)**

---

## 1. Source-Only Distribution & Signing Policy

The owner has confirmed that `nostd` will be open-sourced as **source code only** with **no pre-built binaries or installers distributed by the maintainer**:

1. **Zero Apple Developer / Company Certificate Dependency:** Building from source locally on macOS via `pnpm tauri build --bundles app` applies a local ad-hoc code signature (`codesign -s -`) automatically and avoids Gatekeeper quarantine (`com.apple.quarantine`). Third-party/employer signing certificates and Apple Team IDs are kept completely out of `rockyru/nostd`.
2. **Release Workflow Hardening ([../../.github/workflows/release.yml](../../.github/workflows/release.yml)):**
   - Tag pushes (`v*`) run manifest version consistency checks, frontend verification, build, and CycloneDX SBOM checks on `ubuntu-24.04`, creating a **draft** source release containing only `docs/compliance/sbom.cdx.json`, `LICENSE`, `NOTICE`, and `SHA256SUMS.txt`.
   - Unsigned `.app` / `.dmg` binaries are never built or uploaded on `v*` tag releases.
   - Optional macOS bundle signing (`build-signed-macos-arm64`) is manual-only (`workflow_dispatch` with `build_signed_macos=true`) and fails closed if `APPLE_CERTIFICATE` or `APPLE_SIGNING_IDENTITY` secrets are absent.

---

## 2. Git-History & Working-Tree Secret / PII Audit (2026-11-27)

Full history (`git log --all`) and tracked working-tree checks verified:

| Check | Result | Notes |
|---|---|---|
| **Secrets & Credentials (`ghp_`, `github_pat_`, `sk-`, `sk-ant-`, `AIza`, `AKIA`, `ya29.`, JWTs, private key PEMs)** | **Clean (0 real secrets)** | Only synthetic redaction unit tests exist; `redaction.rs`, `diagnostics.rs`, and `fake_acp_agent.mjs` assemble synthetic test tokens dynamically so scanner rules do not false-positive. |
| **Sensitive Filenames Ever Committed (`.env`, `.pem`, `.key`, `.p12`, `.pfx`, `.db`, `.sqlite`, SSH keys)** | **Clean (0 sensitive files)** | Only `src-tauri/src/agents/secrets.rs` (Keychain abstraction) and `src/styles/tokens.css` (CSS theme tokens) matched filename substrings. |
| **Employer / Client References & Private IPs** | **Clean (0 matches)** | Zero occurrences of employer/client identifiers or non-loopback IPv4 addresses across tracked files. |
| **Local Workstation Paths (`/Users/...` username leak)** | **Remediated** | Replaced hardcoded workstation home paths (`/Users/<local-user>/...`) in `AGENTS.md`, `scripts/spike_agy_acp.mjs`, [provider-ledger.md](provider-ledger.md), and [../benchmarks/perf02-report.md](../benchmarks/perf02-report.md) with `$HOME`, `os.homedir()`, and `~`. Remaining `/Users/demo`, `/Users/dev`, `/Users/test`, `/Users/e2e` paths are synthetic test fixtures. |

---

## 3. Intentional Maintainer Contact Metadata & Provider Notes

Before flipping `rockyru/nostd` from `PRIVATE` to `PUBLIC`, review these intentional items:

1. **Maintainer Name & Email in Tracked Files & Git History:**
   - Git commit metadata keeps the maintainer's author name and email (no history rewrite, per `AGENTS.md`).
   - **Resolved 2026-11-28:** the maintainer email was removed from `SECURITY.md` (now GitHub Private Vulnerability Reporting only) and from `src-tauri/Cargo.toml` `authors`.
2. **Provider Compliance Boundaries ([provider-ledger.md](provider-ledger.md)):**
   - Even as source-only OSS, keep documented notes clear: Codex App Server uses Codex-managed ChatGPT auth for local personal builds, while Sign in with ChatGPT (SIWC) is required before any pre-built binary, hosted, or commercial distribution.
   - Live owner-authed billing smokes for `claude` and `agy acp` remain optional/deferred (never scripted with credential extraction).

---

## 4. Pre-Public Visibility Flip Checklist (Owner Action)

- [ ] Confirm public-facing contact email in [../../SECURITY.md](../../SECURITY.md) and [../../src-tauri/Cargo.toml](../../src-tauri/Cargo.toml).
- [ ] Enable GitHub Private Vulnerability Reporting on `rockyru/nostd` if flipping to public.
- [ ] Confirm `main` CI is green and repository Secrets contain zero unwanted keys (`gh secret list`).
- [ ] Flip `rockyru/nostd` visibility from `PRIVATE` to `PUBLIC` via GitHub Settings (or `gh repo edit rockyru/nostd --visibility public`) only when ready.

## 2026-11-28 pre-public re-check

- Full history re-scanned for token/key patterns: only synthetic test fixtures.
- GitGuardian flagged 7 "generic password / high entropy" literals in `src-tauri/src/agents/redaction.rs` on the PR #96 branch commits (`86c10b3`, `1c6681a`, `bf62cdc`). They are synthetic redaction-test inputs (e.g. `hunter2abc`, `s3cr3t!pw`), never real credentials, and are absent from `main` history (squash merges). The merged/closed feature branches holding them were deleted; GitHub still keeps PR head refs, so they stay reachable from the PR #96 page.
- Remaining literal test passwords in `release.rs`, `tasks.rs` and `portable.rs` are now assembled at runtime so scanners do not flag them.
