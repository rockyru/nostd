# `nostd-context` CLI (SC-15)

A second binary in `src-tauri` (`src/bin/nostd_context.rs`) over the same
context core as the desktop app (`src-tauri/src/context/cli.rs`). No new
crates and no crate split (ADR 0003 §9); arguments are parsed by hand.

```bash
cd src-tauri
cargo build --release --bin nostd-context   # target/release/nostd-context
```

Release binary on Apple Silicon (macOS, commit of SC-15): 3,953,744 bytes
(about 3.8 MiB). The Tauri runtime is not linked in: the binary only
reaches plain Rust modules (context, storage, workspace scope).

The desktop app bundle does not ship this binary yet; build it from source.

## Read-only by design

- `context.db` and `nostd.db` are opened with `SQLITE_OPEN_READ_ONLY` and
  `PRAGMA query_only`. No migration runs. **Schema lockstep:** the CLI
  accepts only the exact schema versions of the app build it was built
  with (`context.db` `SCHEMA_VERSION`, `nostd.db` `LATEST_SCHEMA_VERSION`).
  An older database (app not opened since an upgrade) or a newer one (CLI
  older than the app) is refused; rebuild the CLI from the same commit as
  the app, or open the app once to migrate. A database that cannot be
  opened read-only exits 4: "index unavailable; open the app once".
- **Indexing stays in the app.** The CLI never creates, updates or clears
  the index and never persists packages (`retrieve` builds a package in
  memory only). Enable, index and delete in Settings → Context index.
- Approved memory is included when it is current. If a record would need a
  staleness update (a write), memory is left out of that package.

## Scope

Every command takes ids, never paths. `--workspace` must be a workspace in
`nostd.db`; every `--repo` must be a member of it. Scope is resolved by
`workspace::scope::resolve_scope` over the read-only `nostd.db`: the
registered folder is canonicalized again and refused if it moved or became
a symlink. The repository also needs an enabled, `ready` index row for the
same canonical folder in `context.db`.

## Default paths

The app data directory (Tauri `app_data_dir`, identifier
`io.github.rockyru.nostd`):

| OS | Directory |
|---|---|
| macOS | `~/Library/Application Support/io.github.rockyru.nostd` |
| Linux | `$XDG_DATA_HOME/io.github.rockyru.nostd` or `~/.local/share/io.github.rockyru.nostd` |
| Windows | `%APPDATA%\io.github.rockyru.nostd` |

`--db <context.db>` overrides the index path. `--app-db <nostd.db>`
overrides the registry path; by default it is `nostd.db` next to the index.

## Commands

```text
nostd-context status [--workspace <id>] [--json]
nostd-context search <query> --workspace <id> [--repo <id>]... [--limit N] [--json]
nostd-context retrieve <query> --workspace <id> --repo <id>... [--budget N]
              [--strategy balanced|economy|performance|precision] [--json]
nostd-context inspect --package <id> [--workspace <id>] [--json]
nostd-context serve --mcp --workspace <id> --repo <id>...
```

- `search` without `--repo` searches every indexed member of the workspace.
  `--limit` is 1 to 50.
- `retrieve` runs the SC-08 pipeline with the strategy's time bound. Press
  Ctrl-C to cancel it (exit 6). The output is the same Markdown block the
  app attaches, with an untrusted-data header. `manual` is not offered
  because it needs explicit paths.
- `inspect` re-validates a package the app stored. Without `--workspace`
  it has no workspace check: any package id in this local `context.db` can
  be inspected, because the CLI is a local tool for the index owner (the
  MCP server does not expose `inspect`). With `--workspace`, a package of
  another workspace, or of a workspace that no longer exists, is reported
  as not found (exit 3).
- `--allow-stale` accepts an index the app marked `stale`, `canceled` or
  `indexing`. Without it these exit 4.
- Text output is capped at 48,000 characters and ends with a
  `[truncated: N more characters]` marker when cut.

### JSON output

With `--json`, success prints one object with `"ok": true`:

- `status`: `roots[]` with `workspaceId, repoId, enabled, status, fileCount, chunkCount, generation, lastScanMs`
- `search`: `hits[]` with `repoId, relativePath, startLine, endLine, snippetStartLine, snippet, bm25, estimatedTokens`
- `retrieve`, `inspect`: `package` (digest, scope, budget, `estimatedTokens`,
  `evidenceCount`, `itemStatus`, warnings, excluded counts), `items[]` (no
  bodies), `rendered` (Markdown) and `truncated`

Failure prints `{"ok": false, "error": {"kind", "code", "message"}}` on
stdout and the message on stderr.

## Exit codes

| Code | Kind | Meaning |
|---|---|---|
| 0 | — | ok |
| 1 | `error` | anything else (I/O, schema mismatch, package not stored) |
| 2 | `usage` | bad arguments or input bounds |
| 3 | `scope_denied` | workspace/repository not in scope, moved root, denied or escaping path |
| 4 | `index_unavailable` | no `context.db`, repository not indexed, or index stale |
| 5 | `insufficient_budget` | mandatory items do not fit the budget |
| 6 | `canceled` | canceled (Ctrl-C, MCP cancel) or timed out |

These codes are stable. A search over secrets-looking text replaces the
snippet with `[withheld: possible secret]`.
