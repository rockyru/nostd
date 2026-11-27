# Provider Compliance & Integration Ledger (Phase 0B / `POC-01`, `AI-01..03`)

- **Audit Date:** 2026-11-26
- **Scope:** Local CLI inventory, non-mutating ACP v1 handshake smoke test, fake-agent supervisor verification, and documented compliance boundaries from [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 3.

## 1. Local Provider CLI Inventory

| Provider | CLI / Binary Checked | Local Status (2026-11-27) | Auth / Billing Mode (MVP) | Gate Status |
|---|---|---|---|---|
| **Google Antigravity** | `/Users/rutherbergonia/.local/bin/agy` (`1.5.18`; `1.5.17` at Phase 0B) | **Installed** (`agy acp --stdio` available) | Interactive ACP v1 (`oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform` observed in `initialize`) | **Protocol smoke PASSED; live prompt/billing test DEFERRED** (requires explicit owner login before public release) |
| **OpenAI Codex** | `/opt/homebrew/bin/codex` (`0.172.0`, Homebrew cask) | **Installed** 2026-11-27; owner signed in via Codex (ChatGPT Plus) | Official Codex CLI in PTY; App Server chat eligible for personal local use (see §5; SIWC required before public distribution) | **Live App Server tests PASSED** (`live_codex_turn` & `live_codex_interrupt` against `codex` `0.172.0`) |
| **Anthropic Claude** | `/Users/rutherbergonia/.local/bin/claude` (`2.1.332`) | **Installed** locally | Unmodified official `claude` binary (stream-json prompt mode & interactive PTY); user-managed login, no token interception | **CLI installed; live owner-authed billing smoke DEFERRED** before public release |
| **Ollama / Local** | Local endpoint | Pending Phase 9+ implementation | Local inference (user-managed models) | Pending |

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

## 5. Codex App Server eligibility (`AI-03`, 2026-11-27)

Sources read 2026-11-27:
- https://developers.openai.com/siwc/token-sharing-open-source (and `/sign-in`, `/codex-app-server`, `/preview-limitations`)
- https://developers.openai.com/codex/app-server (redirects to https://learn.chatgpt.com/docs/app-server)

**What the docs allow**
- App Server is "the interface Codex uses to power rich clients (for example, the Codex VS Code extension)", for "a deep integration inside your own product".
- Two ways to use the user's ChatGPT plan:
  1. **Codex-managed auth** (`account/login/start` `{type: "chatgpt"}`): Codex owns the browser OAuth flow, stores and refreshes tokens itself; the client never sees them. The docs state "App-server authentication has never been permitted for commercial or hosted services"; local or open-source apps already using it may continue, and are encouraged to migrate to Sign in with ChatGPT.
  2. **Sign in with ChatGPT token sharing (SIWC)**: the app runs its own PKCE OAuth (`client_id=dynamic_agent_client` registration, `ext_agent_host_id`, `127.0.0.1` loopback redirect, scope `chatgpt.tokens.use.direct`), stores its own tokens (`0600`/OS secure storage), refreshes them, and passes `ACCESS_TOKEN` to `codex app-server` with the `openai_chatgpt_plan` model-provider overrides. Documented for "open-source and locally hosted apps"; paid or remotely hosted apps must use the interest form.

**Assessment for nostd**
- nostd today is a personal, locally run, Apache-2.0 proof of concept (repository private; no distribution). Both routes are within the documented scope for that use.
- **Route 1 (Codex-managed auth) is eligible for personal local use** and keeps ledger rule 2 intact: nostd never reads `~/.codex` or any token; login, storage and refresh stay inside the official binary.
- **Route 2 (SIWC) is required before any public, paid or hosted distribution**, alongside the MASTER_PLAN §3 rules (own credentials only, OS secure storage, no silent API fallback).
- Not permitted under either route: commercial or hosted use of Codex-managed auth, reading Codex credential files, proxying plan usage for other users.

**Read-only smoke** ([../../scripts/spike_codex_app_server.mjs](../../scripts/spike_codex_app_server.mjs) → [codex-app-server-smoke.json](codex-app-server-smoke.json)): `codex app-server --listen stdio://` in `fixtures/sample-workspace`; `initialize` (`clientInfo.name: "nostd"`) and `account/read` (`refreshToken: false`) only.
- `initialize` OK (`userAgent`, `codexHome`, `platformFamily`, `platformOs`).
- `account/read` OK: `type: chatgpt`, `planType: plus`, `requiresOpenaiAuth: true` (existing `codex login` session reused by Codex itself).
- Notifications seen: `account/updated`, `remoteControl/status/changed`. `orphanAfterKill: false`.
- No thread or turn started, no login started, no quota consumed. Email and tokens redacted from the report.

**Protocol notes for implementation** (schema: `codex app-server generate-json-schema --out <dir>`, version-specific):
- Handshake `initialize` → `initialized`; `thread/start` (`cwd`, `model`, `approvalPolicy`, `sandbox`) → `turn/start` (`threadId`, `input: [{type: "text", text}]`); `turn/interrupt`; `thread/resume`.
- Stream: `item/agentMessage/delta`, `item/reasoning/*`, `item/commandExecution/outputDelta`, `item/started`/`item/completed`, `turn/completed` (`completed` | `interrupted` | `failed`), `error` (`willRetry`).
- Approvals (server → client): `item/commandExecution/requestApproval` and `item/fileChange/requestApproval`; decisions `accept`, `acceptForSession`, `decline`, `cancel`. Map to nostd's Ask / Auto-allow; never auto-accept in Ask mode.
- Quota/auth errors must stop and show provider state (`account/rateLimits/read`, `account/updated`); never fall back to API keys.
