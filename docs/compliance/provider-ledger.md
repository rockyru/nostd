# Provider Compliance & Integration Ledger (Phase 0B / `POC-01`, `AI-01..03`)

- **Audit Date:** 2026-11-26
- **Scope:** Local CLI inventory, non-mutating ACP v1 handshake smoke test, fake-agent supervisor verification, and documented compliance boundaries from [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 3.

## 1. Local Provider CLI Inventory

| Provider | CLI / Binary Checked | Local Status (2026-11-26) | Auth / Billing Mode (MVP) | Gate Status |
|---|---|---|---|---|
| **Google Antigravity** | `/Users/rutherbergonia/.local/bin/agy` (`1.5.17`) | **Installed** (`agy acp --stdio` available) | Interactive ACP v1 (`oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform` observed in `initialize`) | **Protocol smoke PASSED; live prompt/billing test DEFERRED** (requires explicit owner login + Phase 4) |
| **OpenAI Codex** | `codex` | **Not installed** on local machine | Official Codex CLI in PTY first; native SIWC + App Server in Phase 4 only after eligibility confirmation | **BLOCKED (CLI absent)** for live auth/billing check |
| **Anthropic Claude** | `claude` | **Not installed** on local machine | Official interactive `claude` terminal in PTY ONLY; never intercept tokens or claim unauthorized consumer OAuth adapter | **BLOCKED (CLI absent)** for live auth/billing check |
| **Ollama / Local** | Local endpoint | Not required in Phase 0B | Local inference (user-managed models) | Deferred |

## 2. Real Observed `agy acp --stdio` v1 Smoke Output

Executed via [../../scripts/spike_agy_acp.mjs](../../scripts/spike_agy_acp.mjs) in [../../fixtures/sample-workspace](../../fixtures/sample-workspace) with read-only `initialize` (`protocolVersion: 1`, `fs.readTextFile: false`, `fs.writeTextFile: false`, `terminal: false`):
- `agy --version`: `1.5.17`
- Response (`id: 1`, `timedOut: false`, `exitCode: 0`):
  - `protocolVersion: 1`
  - `agentInfo: { name: "Antigravity ACP Server", version: "1.5.17" }`
  - `agentCapabilities`: `loadSession: true`, `promptCapabilities` (`image: true`, `audio: false`, `embeddedContext: true`), `sessionCapabilities` (`resume`, `close`, `load`, `list`, `additionalDirectories`), `auth.logout`
  - `authMethods`: `oauth-personal` ("Log in with Google"), `oauth-business` ("Log in with Gemini Enterprise"), `gemini-api-key`, `agent-platform`
- Process cleanup: `orphanAfterKill: false` (`SIGTERM` cleanly exited process with code `0`).
- No prompts were sent, no quota was consumed, no `--login` flow was scripted, and `agy -p` was not wrapped.

## 3. Fake-Agent Protocol Harness Verification (`src-tauri/src/agents/`)

Executed via Rust `AcpClient` against [../../fixtures/fake-agents/fake_acp_agent.mjs](../../fixtures/fake-agents/fake_acp_agent.mjs) covering:
- `normal`, `fragmented` (split TCP/pipe JSON chunks), `out-of-order` notifications/unknown IDs
- `invalid-json` line recovery without reader crash
- `stderr-flood` (>400 KB stderr bounded to 64 KiB ring + `Bearer`/`api_key`/`sk-` secret redaction)
- `permission-flow` (`session/request_permission` honoring explicit `AllowOnce` and `Deny`)
- `timeout` (`TIMEOUT` typed error + PID cleanup verified dead after `shutdown()`)

## 4. Mandatory Rules Preserved for Phase 4

1. **Zero silent API fallback:** On auth expiration or subscription quota exhaustion, display exact provider status and stop; never silently switch to metered API billing.
2. **Zero credential extraction:** Never read external CLI credential stores or automate interactive login prompts.
3. **Provider-specific surfaces:** Interactive PTY for Claude (`claude`), official CLI first / verified SIWC for Codex, genuine interactive ACP v1 client for `agy acp`.
