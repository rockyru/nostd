# nostd user guide

This guide covers using nostd day to day after you have built it
([README → Build from source](../README.md#build-from-source)). Every
section links to a more detailed guide where one exists.

> **Status:** nostd is pre-1.0 and built for macOS on Apple Silicon. Windows
> and Linux builds are experimental. Many flows are covered by unit and
> end-to-end tests but have not been tried against every real provider. See
> [Known limitations](#known-limitations).

## 1. First launch

1. Open `nostd.app` (or run `pnpm tauri dev`).
2. Choose **Open Folder** and pick a Git repository. nostd keeps all file
   access inside the folder you open: `..` traversal and symlink escapes are
   rejected.
3. The window has three modes. Switch between them with the mode switcher or
   the keyboard:

| Mode | Shortcut | What it is for |
|---|---|---|
| **Editor** | `⌘1` | Files, Monaco editor, diffs, search, Git, terminal |
| **Agents** | `⌘2` | AI coding sessions, tasks, specs, reviews |
| **Ops** | `⌘3` | GitHub, Actions, deployments, SSH servers, diagnostics |

Other useful shortcuts: `⌘K` / `⌘⇧P` command palette, `⌘S` save,
`⌘\` split editor, `` ⌃` `` toggle the terminal drawer, `⌘,` settings.

**Settings** (the gear at the bottom of the left rail, or `⌘,`) opens as a
dialog with one tab per category: General, AI, Context, Remote, Extensions
and System. Use the arrow keys to move between tabs and `Esc` to close.

nostd does not need an account and sends no telemetry. Data lives in the
app data directory (macOS: `~/Library/Application Support/io.github.rockyru.nostd/`).

## 2. Editor mode

- **Files and tabs:** open files from the explorer. Unsaved buffers are
  recovered after a crash or restart. Large and binary files open in a
  read-only guard rather than the editor.
- **Diffs:** toggle inline or side-by-side diff for changed files.
- **Search:** workspace search uses `rg` when it is installed.
- **Git:** the status bar shows branch, dirty state and ahead/behind. You
  can stage, view diffs, create branches and worktrees. nostd never commits
  or pushes on its own.
- **Terminal:** multi-tab PTY terminals. Closing a tab or quitting the app
  stops the whole child process group.
- **Language servers:** if a language server for the file type is on your
  `PATH`, nostd shows diagnostics, completions and hover.
- **Preview:** open a localhost URL in the preview pane with viewport
  presets and captured console errors.
- **External IDE:** hand the current file to VS Code or Zed.

## 3. AI agents (Agents mode)

nostd runs official provider tools and your existing subscriptions. It
never switches from a subscription to a paid API without asking you.

| Provider | What you need |
|---|---|
| Claude | The official `claude` CLI, logged in with `claude` itself |
| Codex | The official `codex` CLI, logged in with `codex` itself |
| Antigravity | `agy` on your `PATH` (ACP over `agy acp --stdio`) |
| Ollama | A local `ollama` server on `127.0.0.1:11434` |
| OpenRouter / OpenAI API / Anthropic API | An API key in **Settings → AI**. These are metered, opt-in and stored only in the macOS Keychain or an environment variable |

Starting a session:

1. Pick a provider and model in the composer.
2. Choose **Ask** (approve each tool call) or **Auto-allow**. Send with
   `⌘↵` (or `⇧⌘↵` to auto-allow).
3. Each session can run in its own Git worktree so agent edits stay
   isolated from your working copy.
4. Review proposed diffs inline, answer question cards, and press **Stop**
   to cancel a turn.

**Token and effort defaults** are in **Settings → AI**, or per
repository in `nostd.yaml` (see [§7](#7-project-configuration-nostdyaml)).

**Reviews:** start a review of a session, branch or PR. Findings can be
fixed or dismissed, and commit or PR steps always need your approval.

### Following chats from your phone

You can follow and drive chats from an iPhone (or any phone) while you're
away from the Mac. It's off until you turn it on, and each chat stays
private until you share it. A newly paired phone can only view; you decide
on the Mac whether it may also send messages, stop turns and approve.

1. Install [Tailscale](https://tailscale.com) on the Mac and the phone and
   sign in to both with the same account.
2. In **Settings → Remote**, turn on **Allow paired phones to
   follow chats**. Press **Find Tailscale name** and **Save**.
3. Copy the `tailscale serve` command shown there and run it once in a
   terminal. It publishes nostd only to your own devices, over HTTPS.
4. Press **Pair a phone** and scan the QR code with the phone camera (or
   open the address and type the 6-digit code; it expires after 2 minutes).
   If no address is saved, pairing uses the Mac's Tailscale name; without
   one it asks you to set the address first.
5. In Safari, tap Share → **Add to Home Screen** to open it like an app.
6. Before you leave, open each chat's ⋯ menu and choose **Share to
   Phone**. Shared chats show an **On phone** label; **Stop Sharing to
   Phone** hides one again. Sharing is not kept after nostd restarts.
7. To work from the phone, tick **Can send messages, stop turns and
   approve tool calls** under the phone in **Paired devices**. The phone
   then shows a message box, a **Stop** button while the agent works, and
   **Allow once** / **Deny** on approval requests. "Always allow" is only on
   the Mac. Whichever side answers an approval first wins.

Messages from the phone use the chat's last model and effort and appear in
the chat on the Mac too. Everything a phone does is listed under **Recent
phone actions**. While a phone that may approve is paired, shared chats
wait 30 minutes (instead of 5) for an approval before denying it.

nostd only listens on `127.0.0.1`; Tailscale carries the traffic. The Mac
has to be awake, and a closed lid on battery puts it to sleep. Remove a
phone under **Paired devices** to cut it off at once. Design:
[ADR 0004](adr/0004-remote-session-control.md).

## 4. Tasks, specs and spec-driven work (optional)

Tasks in **Direct** mode just run an agent. If you want more structure,
add a spec (`.nostd/specs/SPEC-NNN-<slug>/spec.md`) with requirements
(`REQ-001`) and acceptance criteria (`AC-001`), then pick a workflow mode
(Plan first, Spec lean, Spec full). Gates make sure the approved spec and
plan match the current files before a run starts. Existing Spec Kit
`.specify/` folders can be imported read-only.

Full guide: [docs/specs/README.md](specs/README.md).

## 5. Context index (optional)

Turn on indexing per repository in **Settings → Context**. nostd then
builds local, budgeted context packages for agent prompts. Secret-like files
(`.env*`, keys, credentials) are never indexed or sent. Nothing is uploaded
unless you attach a package to a prompt yourself.

- Guide: [docs/context/README.md](context/README.md)
- Command-line access: [docs/context/cli.md](context/cli.md)
- Read-only MCP server for other agents: [docs/context/mcp.md](context/mcp.md)

## 6. Multi-repository workspaces

A workspace groups several repositories. Use the workspace switcher to add
repositories, set their order and dependencies, and choose which
repositories an action applies to. From a workspace you can:

- run one task across repositories in dependency order (each in its own
  worktree);
- see GitHub status across repositories in Ops;
- plan a coordinated release where each step is a workflow dispatch or a
  manual checklist item;
- export or import the layout as `.nostd/workspace.json`.

## 7. Project configuration (`nostd.yaml`)

A `nostd.yaml` at the repository root describes the project for Ops and
agents. It must never contain credentials: fields such as `token:`,
`password:`, `api_key:`, `secret:` and `private_key:` are rejected.

```yaml
schema_version: 1
project:
  name: My App
  repository: owner/my-app
environments:
  staging:
    type: ssh
    server_ref: staging-host   # an SSH profile name in nostd, not a secret
    branch: main
    workflow: deploy.yml
  production:
    type: ssh
    server_ref: prod-host
    branch: main
    workflow: deploy.yml
    approval_required: true    # production without this is flagged
review:
  min_severity: high
  require_human_approval: true
  exclude:
    - "docs/**"
agent_workflow:
  enabled: true
```

## 8. Ops mode: GitHub, deployments and servers

**GitHub** uses your authenticated `gh` CLI (`gh auth login`). nostd
browses PRs and Actions runs, shows bounded and redacted job logs, opens
`nostd/pr-<n>` review worktrees, and can dispatch, rerun or roll back
workflows. Production actions need an explicit confirmation, and a
dispatch is not reported as a successful deploy until the run and health
checks agree.

**SSH servers** use your system `ssh` and `sftp`:

1. Add a server profile (host, user, port and optionally an identity file
   path; your SSH agent also works). nostd runs `ssh` non-interactively and
   does not store passwords or private keys.
2. Verify the host key on first connect. A changed key is refused.
3. Open remote terminals, transfer files over SFTP, and view CPU, memory,
   disk and services (systemd, Nginx, SSL, Docker, cron, UFW). Inspection is
   read-only by default. Changes need confirmation and are written to a local
   audit log.

**Diagnostics:** attach CI or server logs to an agent prompt. Tokens,
private keys and credential URLs are removed first.

## 9. Privacy and data

- No telemetry and no account.
- Provider logins stay with the official CLIs. API keys go in the Keychain.
- `nostd.db` (workspaces, tasks, specs, audit) and `context.db` (index,
  memory) stay on your machine.
- Remote control is off by default. When on, a paired phone can read only
  the chats you shared (secrets redacted); only a hash of each phone's key is stored. Delete them from Settings or remove the app
  data directory.

## Known limitations

- macOS Apple Silicon is the only primary target. Windows: see
  [WINDOWS.md](WINDOWS.md). Linux is checked in CI only.
- Live Claude, Codex and Antigravity billing and account flows haven't all
  been checked against real accounts by the maintainer.
- Only one app instance should run at a time. A second instance can
  interrupt the first one's task runs.
- Agent sessions don't survive a restart. Interrupted runs are marked failed.
- Validation commands run repository code with your user permissions and
  no sandbox.
- The `nostd-context` CLI isn't bundled with the app. Build it from source.

Per-feature gaps are tracked in [STATUS.md](STATUS.md).

## Getting help

- Bugs and feature requests: [GitHub issues](https://github.com/rockyru/nostd/issues)
- Security issues: see [SECURITY.md](../SECURITY.md). Don't open a public issue.
