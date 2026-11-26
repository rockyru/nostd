# Security Policy

## Supported Versions

| Version | Supported |
|---|---|
| `0.1.x` | Yes (active development) |

## Reporting a Vulnerability

Please do **not** report security vulnerabilities through public GitHub issues.

1. Use GitHub Private Vulnerability Reporting on `rockyru/nostd` (`Security` -> `Advisories` -> `Report a vulnerability`), or
2. Contact the maintainer directly (`rmbergonia1@up.edu.ph`) with:
   - Affected component (frontend IPC, workspace I/O, SSH/SFTP, GitHub CLI, agent supervisor, or infrastructure gates)
   - Reproduction steps or proof of concept
   - Impact assessment

We aim to acknowledge reports within **72 hours** and provide a remediation timeline after triage.

## Security Architecture & Guarantees

`nostd` enforces strict local-first and operational safety boundaries:

- **Typed Scoped IPC Only:** Every Tauri command uses strongly typed inputs/outputs and structured `AppError` responses. Generic shell `execute(command)` IPC and arbitrary filesystem/shell Tauri plugins are prohibited.
- **Workspace Path Canonicalization:** File reads, directory listings, atomic writes (`temp` + `sync_all` + `rename`), and external editor handoffs canonicalize targets and verify containment inside the opened workspace root, rejecting `..` traversal, NUL bytes, and symlink escapes.
- **Subprocess & PTY Supervision:** External tools (`ssh`, `sftp`, `ssh-keyscan`, `git`, `gh`, `open`, agent CLIs) are invoked with explicit allowlists and argument arrays—never shell string interpolation. PTY sessions terminate their entire child process group on close and app exit.
- **SSH Host-Key Verification:** Unknown or changed SSH host keys are rejected unless explicitly pinned and trusted via `known_hosts`.
- **Production & Destructive Action Gates:** Production workflow dispatches, rollbacks, Nginx/systemd mutations, and firewall changes require explicit confirmation gates and produce local audit records.
- **CSP & Secret Redaction:** `tauri.conf.json` enforces `default-src 'self'` with Vite-bundled workers (`worker-src 'self' blob:`). Tokens, PEM keys, and credential URLs are redacted before diagnostics or logs are surfaced or persisted.
