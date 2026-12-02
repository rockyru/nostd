# ADR 0004: Remote Session Control from a Phone

- **Status:** Accepted (owner-approved, 2026-12-02)
- **Date:** 2026-12-02
- **Inputs:** [MASTER_PLAN.md](../MASTER_PLAN.md) §15 (remote development: loopback by default, no public exposure without an explicit decision), [ADR 0003](0003-spec-and-context-engines-foundation.md) decision 8 (no new event bus)

## Context

The owner wants to keep working with agent sessions from an iPhone while away from the laptop: watch a turn, send the next prompt, stop it, and answer approval requests. Sessions run inside the desktop app (`AgentManager`), which already exposes everything needed through typed methods (`get_session_detail_since`, `send_prompt_with_options`, `cancel_prompt`, `respond_permission`). The hard parts are reachability from outside the home network, a trusted HTTPS origin on iOS, authentication and the blast radius of a stolen phone.

## Decisions

1. **Embedded server, off by default.** A `RemoteControlService` in `src-tauri/src/remote/` runs an HTTP server only after the user enables it in Settings. It binds to `127.0.0.1` only. There is no LAN or `0.0.0.0` option in RC-1–RC-3.

2. **Reachability through Tailscale, not a hosted service.** The user publishes the loopback port to their own tailnet with `tailscale serve` (shown in Settings, never run by nostd). This gives a real HTTPS certificate on `<mac>.<tailnet>.ts.net`, which iOS needs for an installable web app, service workers and Web Push. nostd may read `tailscale status --json` (argument array, no shell) to prefill the public URL. A self-signed certificate is rejected: iOS Safari does not install PWAs or register service workers on untrusted origins.

3. **Client is a PWA served by the same server.** A separate Vite entry (`remote.html`), installed with Add to Home Screen. No native iOS app, no App Store, no Apple developer account.

4. **Pairing with a one-time code; per-device tokens.** Settings shows a QR code holding the public URL and a 6-digit one-time code. Pairing never falls back to the loopback address (on the phone it is the phone itself): with no saved URL it asks Tailscale for this Mac's name and saves it, otherwise it refuses. The code expires after 2 minutes, is single use and is invalidated after 5 wrong attempts. Pairing returns a 256-bit random device token; only its SHA-256 is stored (`remote_devices`, migration v23) with the device name, scope, creation and last-seen time. Devices can be revoked one by one; revocation takes effect on the next request. The token lives in the phone's local storage and is sent as a `Bearer` header (no cookies, so DNS rebinding and CSRF cannot ride an ambient credential).

5. **Two scopes.** `view` reads session lists and transcripts. `control` (RC-2) adds prompt, stop and approve/deny. A device is paired as `view`; the owner upgrades it to `control` on the desktop.

5a. **Chats are shared one by one (opt-in).** A chat is invisible to every phone until the user chooses **Share to Phone** in its menu on the Mac; **Stop Sharing to Phone** hides it again on the next request. An unshared chat answers `404`, the same as a missing one. The flag lives on the live session and is not saved, so after a restart or resume a chat is private again. Pairing decides *which devices* may connect; sharing decides *which chats* they see.

6. **Typed allowlist, not a pipe.** The HTTP API maps one-to-one onto `AgentManager` methods. Never exposed remotely: terminals, file reads or writes, git, starting sessions in arbitrary folders, `set_approval_mode(Auto)`, provider keys or settings. Event payloads pass through `redact_json_strings`; `stderr_preview` is not sent.

7. **Polling, not WebSockets.** In line with ADR 0003 decision 8 the phone polls `GET /api/sessions/{id}?since=N` (about 1.5 s while visible, paused when hidden). Polling survives iOS suspending background tabs without reconnect logic.

8. **User prompts recorded in the backend.** Prompts are not in the agent event log (the desktop store tracks them). `AgentManager` keeps a bounded per-session prompt log (text plus the sequence it followed), seeded from the saved conversation on resume, so the phone can show both sides of the chat.

9. **Approvals: first answer wins (RC-2).** Desktop and phone both see a pending approval; whichever answers first resolves it and the other side clears it (a late answer gets `409 Already answered`). The phone can only *allow once* or *deny*; "always allow" stays on the Mac. Every remote action is written to `remote_audit` (migration v24: device, chat, action, 140-character redacted preview, 500 rows kept) and listed under Settings → Remote control. A shared chat waits 30 minutes instead of 5 for an approval while the server runs and at least one `control` device is paired.

9a. **Phone prompts (RC-2).** `POST /api/sessions/{id}/prompt` starts a turn only on an idle chat (the busy check runs under the same lock that marks the turn running; a second prompt gets `409`) and answers `202` once it runs; the reply streams through normal polling. It reuses the chat's last model and effort so it runs like the desktop's, is capped at 20,000 characters, and has no attachments. The desktop receives `remote:prompt` and `agent:state-changed`, adds the prompt to its chat, follows the turn and saves the chat when it ends. `POST …/stop` cancels the running turn.

10. **Notifications through Web Push from the Mac (RC-3).** The desktop signs VAPID pushes and sends them straight to Apple's push service: no nostd server. Push subscriptions are stored per device and removed on revoke.

11. **The Mac must be awake.** While remote control is enabled and a turn is running, nostd holds a macOS idle-sleep assertion (RC-3). A closed lid on battery still sleeps; Settings says so.

## Slices

| Slice | Scope |
|---|---|
| RC-1 | Server (loopback), pairing, `remote_devices`, per-chat Share to Phone, prompt log, read-only PWA (shared sessions, transcript, pending approvals shown), Settings card with `tailscale serve` instructions |
| RC-2 | `control` scope (per device, set on the Mac): prompt, stop, allow-once/deny in shared chats, first-answer-wins, audit log, longer permission wait |
| RC-3 | Web Push (approval needed, turn finished), sleep assertion |
| RC-4 (optional, needs its own ADR) | End-to-end encrypted relay for use without Tailscale |

## Consequences

- No new hosted service, no new account, and no inbound port on any network interface other than loopback.
- Remote access is only as strong as the user's tailnet plus the device token. A stolen unlocked phone can read the shared transcripts (and, with `control`, approve tool calls in them) until the device is revoked.
- Per-chat sharing means planning ahead: a chat not shared before leaving the Mac cannot be reached from the phone.
- New dependencies: `axum` (HTTP server) and `qrcode` (SVG QR codes); tokio gains the `net` feature.
- The phone UI duplicates a small part of the desktop transcript rendering; shared logic should move into `src/utils/` when it is touched.

## Rejected alternatives

- *Every open chat visible to a paired phone:* more convenient away from the desk, but the owner chose per-chat opt-in so only deliberately shared work leaves the Mac.

- *Self-signed TLS with certificate pinning:* iOS will not install a PWA or run a service worker on it.
- *LAN binding:* the owner's use case is away from home; LAN exposure adds risk without serving it.
- *Hosted relay now:* a hosted service is out of MVP scope and changes the provider-eligibility analysis (MASTER_PLAN §3); kept as optional RC-4.
- *Claude Code's own remote control:* covers only Claude sessions and bypasses nostd's approvals and audit.
- *Native iOS app:* signing, review and APNs credentials for no capability the PWA lacks.
