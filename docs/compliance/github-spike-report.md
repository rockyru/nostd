# Private Sandbox GitHub Read-Only API Spike Report (Phase 0B / `GH-01`)

- **Spike Date:** 2026-11-26
- **Script:** [../../scripts/spike_github_readonly.mjs](../../scripts/spike_github_readonly.mjs)
- **Rust Module:** [../../src-tauri/src/github/mod.rs](../../src-tauri/src/github/mod.rs)
- **Sandbox Repository:** `rockyru/nostd` (`PRIVATE`)
- **Authentication Transport:** User-authenticated `gh` CLI (`2.89.0`) via read-only `--method GET` argument arrays; zero raw tokens persisted or logged.

## Observed Live Sandbox Results

| Check | Outcome | Evidence |
|---|---|---|
| `GET /repos/rockyru/nostd` | **PASSED (`200`)** | Confirmed `visibility: "private"`, observed `ETag` (`etagObserved: true`), `X-RateLimit-Limit: 5000`, `X-RateLimit-Remaining: 4933` |
| Conditional `GET` (`If-None-Match: <etag>`) | **PASSED (`304`)** | Returned `HTTP 304` (`conditionalGetStatus: 304`), proving ETag polling saves rate-limit budget |
| `GET /repos/rockyru/nostd/pulls?state=all&per_page=5` | **PASSED (`200`)** | Parsed cleanly (`pullsCount: 0`) |
| `GET /repos/rockyru/nostd/actions/runs?per_page=5` | **PASSED (`200`)** | Parsed cleanly (`workflowRunsTotalCount: 0`) |
| Missing/Denied Repo Probe | **PASSED (`404`)** | Handled `Not Found (HTTP 404)` cleanly without exposing auth headers or credentials |

## Rust Client Unit Coverage

Verified via `MockGitHubTransport` in [../../src-tauri/src/github/mod.rs](../../src-tauri/src/github/mod.rs):
- Compile-time read-only `GitHubMethod::Get` boundary
- `Link` (`rel="next"`) pagination parsing and `304 Not Modified` handling
- Typed mapping for `401` (revoked/bad credentials), `403` rate-limit exhaustion (`X-RateLimit-Remaining: 0`), `403` permission denied, and repo-slug injection rejection (`../evil`, `-bad/repo`)
