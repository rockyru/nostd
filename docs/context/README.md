# Context index (user guide)

The context index helps nostd pick relevant files for agent prompts. It is
off until you turn it on, one repository at a time, in **Settings →
Context index**.

## What is indexed

- Text files of an enabled repository, as listed by `rg --files` (or
  `git ls-files`, or a walk that skips hidden paths). Files that git
  ignores are not indexed.
- Files over 512 KiB, binary files, minified files and lock files are
  skipped.
- Files on the deny list are never indexed, previewed or sent, even if you
  name them explicitly:
  - Folders: `.git`, `node_modules`, `target`, `dist`, `.pnpm-store`,
    `vendor`, `.ssh`, `.gnupg`, `.aws`, `.docker`, `.kube`,
    `.claude/worktrees`, and `.nostd` except `.nostd/specs`.
  - Names: `.env*`, `id_rsa*`, `id_dsa*`, `id_ecdsa*`, `id_ed25519*`,
    `.netrc`, `.npmrc`, `.yarnrc*`, `.pypirc`, `.pgpass`, `.vault-token`,
    `.dev.vars`, `.git-credentials`, `.htpasswd`, `auth.json`,
    `credentials.json`, `*.tfstate*`.
  - Extensions: `.pem`, `.key`, `.p12`, `.pfx`, `.jks`, `.keystore`,
    `.keychain(-db)`, `.tfvars`, `.ppk`, `.kdbx`, `.gpg`, `.asc`.
  - Paths: `.cargo/credentials(.toml)`, `.config/gh/hosts.yml`.
- Content that looks like a secret is withheld from search snippets,
  package previews and rendered packages. It may still be in the index
  itself, which stays on your machine.

## Where data lives

Everything is local, in the app data directory (macOS:
`~/Library/Application Support/io.github.rockyru.nostd/`):

- `context.db` (plus `-wal` / `-shm`), owner-only permissions: the index,
  built context packages (metadata only, no file bodies) and approved
  engineering memory.
- `nostd.db`: workspaces, tasks, specs, evidence and Ops links.

Nothing is uploaded by indexing. A package is only sent when you attach it
to an agent prompt yourself.

## How to delete

- **Clear** (per repository) deletes that repository's index rows and
  checkpoints the WAL. Turning the toggle off stops indexing and watching.
- **Delete all memory** removes every memory record of the workspace.
  **Export memory** first if you want a copy.
- Removing a repository from a workspace deletes its index rows. Removing
  a workspace also deletes its packages and memory.
- To delete everything, quit nostd and delete `context.db`, `context.db-wal`
  and `context.db-shm`.

## Outside the app

`nostd-context` (built from source) reads the same index read-only from a
terminal or as a local stdio MCP server for agents. It never writes the
index. See [cli.md](cli.md) and [mcp.md](mcp.md).

Retrieved text is untrusted data. It is labelled as such in every package,
and instructions inside files are never followed.
