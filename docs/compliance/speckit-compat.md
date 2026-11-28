# Spec Kit CLI compatibility matrix (SC-13)

nostd can optionally run three `specify` commands after a preview and a
confirmation: `init --here --integration <key>`, `integration upgrade <key>`
and `integration status` (`src-tauri/src/specs/speckit_actions.rs`).
`--force` is never passed (and is refused when requested), extensions are
never installed, and nostd never installs the CLI itself
(`uv tool install specify-cli` is the user's step).

The `specify` CLI is **not installed on the build machine**, so no real CLI
version has been exercised. The only tested rows run against a FAKE
`specify` test double (`src-tauri/tests/fixtures/speckit-fake/specify`),
injected by path in Rust tests only; production resolves the binary through
the allowlist in `platform::resolve_specify_binary`.

Integration keys must match `^[a-z0-9-]{1,32}$` and may not start with `-`. The integration command
directories listed in a preview (`.claude/skills/`, `.github/agents/`,
`.github/prompts/`, `.gemini/commands/`, `.cursor/skills/`,
`.agents/skills/`) are all listed for every key, because the key → directory
mapping has not been verified.

Review hardening: `.specify/` as a whole (constitution, init options, any
existing file) is part of the dirty check; every file under the documented
paths and every file dirty before the run is content-hashed before and after
and changes are reported from the hashes, not only from `git status`.
Existing gitignored documented paths are listed and need an explicit
acknowledgement (`acknowledgeIgnored`) to run. One action per repository at a
time. The binary is re-resolved at run time and must match the previewed
path, size and mtime.

| FAKE double | claude | init_here with a gitignored `.claude/` | tested: ack required, overwrite reported by hash |
| FAKE double | claude | init_here after the binary changed | tested: refused |

| CLI version | Integration | Action | Status |
| --- | --- | --- | --- |
| any real release | claude | init_here | untested: CLI not installed on the build machine |
| any real release | claude | integration_upgrade | untested: CLI not installed on the build machine |
| any real release | claude | integration_status | untested: CLI not installed on the build machine |
| any real release | copilot | init_here | untested: CLI not installed on the build machine |
| any real release | copilot | integration_upgrade | untested: CLI not installed on the build machine |
| any real release | copilot | integration_status | untested: CLI not installed on the build machine |
| any real release | gemini | init_here | untested: CLI not installed on the build machine |
| any real release | gemini | integration_upgrade | untested: CLI not installed on the build machine |
| any real release | cursor | init_here | untested: CLI not installed on the build machine |
| any real release | cursor | integration_upgrade | untested: CLI not installed on the build machine |
| any real release | other keys | any | untested: CLI not installed on the build machine |
| FAKE double (`specify fake 0.0.0`) | claude | init_here | tested: exact argv, no `--force`, artifacts verified, changed paths reported |
| FAKE double | claude | integration_upgrade | tested: argv, changed paths, constitution not listed |
| FAKE double | (none) | integration_status | tested: read-only, no changed paths |
| FAKE double, `noop` mode | claude | init_here | tested: exit 0 without artifacts reported as failure |
| FAKE double, `fail` mode | claude | init_here | tested: non-zero exit reported as failure with output |
| FAKE double, `sleep` mode | claude | init_here | tested: timeout kills the process group |
| FAKE double | claude | init_here with a dirty `.claude/skills/` | tested: preview blocked, never run |

Agent-side commands (`/speckit.<cmd>` or `/speckit-<cmd>`) are only inserted
into a session's composer draft; their behaviour depends on the agent and is
not covered here.
