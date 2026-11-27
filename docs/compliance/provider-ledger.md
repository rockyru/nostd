# Provider Compliance & Integration Ledger (Phase 0B / `POC-01`, `AI-01..03`)

- **Audit Date:** 2026-11-26
- **Scope:** Local CLI inventory, non-mutating ACP v1 handshake smoke test, fake-agent supervisor verification, and documented compliance boundaries from [../MASTER_PLAN.md](../MASTER_PLAN.md) Section 3.

## 1. Local Provider CLI Inventory

| Provider | CLI / Binary Checked | Local Status (2026-11-27) | Auth / Billing Mode (MVP) | Gate Status |
|---|---|---|---|---|
| **Google Antigravity** | `/Users/rutherbergonia/.local/bin/agy` (`1.5.18`; `1.5.17` at Phase 0B) | **Installed** (`agy acp --stdio` available) | Interactive ACP v1 (`oauth-personal`, `oauth-business`, `gemini-api-key`, `agent-platform` observed in `initialize`) | **Protocol smoke PASSED; live prompt/billing test DEFERRED** (requires explicit owner login before public release) |
| **OpenAI Codex** | `/opt/homebrew/bin/codex` (`0.172.0`, Homebrew cask) | **Installed** 2026-11-27; owner signed in via Codex (ChatGPT Plus) | Official Codex CLI in PTY; App Server chat eligible for personal local use (see §5; SIWC required before public distribution) | **Live App Server tests PASSED** (`live_codex_turn` & `live_codex_interrupt` against `codex` `0.172.0`) |
| **Anthropic Claude** | `/Users/rutherbergonia/.local/bin/claude` (`2.1.332`) | **Installed** locally | Unmodified official `claude` binary (stream-json prompt mode & interactive PTY); user-managed login, no token interception | **CLI installed; live owner-authed billing smoke DEFERRED** before public release |
| **Ollama / Local** | Loopback HTTP (`http://127.0.0.1:11434`, configurable in Settings) | **Implemented** (`ollama` daemon not installed locally; unit & mock-HTTP streaming tests passing) | Local loopback-only inference (no credentials sent; non-loopback URLs rejected) | **Implemented & verified via mock HTTP/E2E** (see §6) |
| **OpenRouter / OpenAI API / Anthropic API** | HTTPS API (`ureq` + native TLS) | **Implemented** (opt-in only; mock-HTTP SSE/auth/429/cancel tests passing) | Opt-in metered API billing; OS Keychain (`keyring`) or process env var only | **Implemented & verified via mock HTTP/E2E** (see §6) |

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

## 6. Local Ollama & Opt-In Metered API Providers (`AI-05`, 2026-11-27)

Implemented in `src-tauri/src/agents/secrets.rs`, `src-tauri/src/agents/http_provider.rs`, `src-tauri/src/agents/manager.rs`, and `src/features/settings/AiProvidersCard.vue`:

1. **Ollama (`local`):**
   - Connects strictly to validated loopback HTTP endpoints (`127.0.0.1`, `localhost`, or `[::1]`; default `http://127.0.0.1:11434`) via `validate_ollama_endpoint`. Non-loopback hostnames, credentials in URLs, and non-`http` schemes are rejected.
   - Discovers installed models via `GET /api/tags` and streams responses via `POST /api/chat` NDJSON with mid-stream cancellation and token usage reporting. No API keys or external requests are issued.
2. **Opt-In Metered API Providers (`openrouter`, `openai-api`, `anthropic-api`):**
   - Explicitly labelled `API` in the provider picker and gated behind explicit user opt-in in **Settings → AI Providers** (`AiProvidersCard.vue`).
   - API keys are resolved exclusively from OS Keychain (`keyring` crate: Apple Keychain, Windows Credential Manager, Linux Secret Service) or user-set process environment variables (`OPENROUTER_API_KEY`, `OPENAI_API_KEY`, `ANTHROPIC_API_KEY`). Keys are **never** stored in SQLite, `localStorage`, or workspace files.
   - Raw configured API keys are scrubbed from error messages and bounded stderr buffers before secret redaction (`redact_secrets`), and `HTTP 401/403` or `HTTP 429` responses surface actionable provider errors directly.
3. **Zero Silent Fallback Preserved:**
   - Configuring an API key for OpenRouter, OpenAI API, or Anthropic API never causes `claude-terminal`, `codex`, or `antigravity` subscription sessions to fall back to metered API billing on auth expiry or rate limits. Each provider runs only when explicitly selected by the user.
