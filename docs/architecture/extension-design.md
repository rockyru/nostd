# Extension Architecture Design (Phase 9)

- **Status:** Proposed Design (Post-1.0 Roadmap)
- **Target License Compatibility:** `Apache-2.0` (`nostd` core) — extensions run out-of-process or in WASI/Wasm sandboxes and never require linking GPL code into the desktop binary.

## 1. Design Goals

1. **Zero Core Bloat:** Keep idle memory under the `< 400 MB` Apple Silicon budget (`docs/benchmarks/phase8-report.md`). Extensions must be lazy-loaded and isolated from the main WebKit UI process.
2. **Typed Scoped Capabilities Only:** Extensions declare required capabilities in a static manifest (`nostd-extension.json`). There is **no** raw filesystem access outside the canonical workspace root and **no** generic `execute(command)` privilege.
3. **Process & Resource Supervision:** Out-of-process extensions must be spawned with explicit argument arrays, bounded stdout/stderr buffers, secret redaction, and process-group termination on disable or app exit.
4. **Strict CSP Isolation:** Extensions cannot inject arbitrary remote scripts into the main Vue 3 / Monaco webview (`default-src 'self'`). Custom views use typed JSON-RPC view descriptors or sandboxed iframe/panel contracts.

## 2. Runtime Isolation Model

| Extension Tier | Isolation Boundary | Intended Use Cases |
|---|---|---|
| **Declarative Contributions** | Static JSON manifest (no code execution) | Language/LSP binary registrations, file-icon mappings, theme tokens, command palette entries |
| **WASM / WASI Component** (Preferred) | In-process `wasmtime` sandbox with fuel/memory caps | Formatters, custom diff/linter analyzers, log parsers, telemetry normalizers |
| **Supervised Helper Process** | Dedicated stdio JSON-RPC 2.0 child process (`ACP`-style) | External CLI adapters, custom GitHub/CI providers, specialized language bridges |

## 3. Capability Manifest (`nostd-extension.json`)

```json
{
  "id": "org.example.docker-lint",
  "version": "0.1.0",
  "runtime": "wasm-component",
  "entrypoint": "dist/plugin.wasm",
  "capabilities": {
    "workspaceRead": ["Dockerfile", "*.dockerfile"],
    "workspaceWrite": [],
    "commandsAllowlist": [],
    "networkHosts": [],
    "uiPanels": ["sidebar-diagnostics"]
  },
  "limits": {
    "maxMemoryMb": 32,
    "maxExecutionMs": 1500
  }
}
```

### Capability Enforcement Rules
- `workspaceRead` / `workspaceWrite`: Resolved by Rust `WorkspaceService` with canonical path containment; traversal (`..`), NUL bytes, and symlink escapes are rejected before data reaches the extension.
- `commandsAllowlist`: Only pre-approved binary names + fixed subcommand schemas; user confirmation required at install time and before first invocation.
- `networkHosts`: Denied by default (`[]`); no extension may read SSH keys, GitHub tokens, or SQLite settings tables directly.
- `uiPanels`: Extensions emit structured DTOs (`DiagnosticItem`, `TreeNode`, `MarkdownCard`) rendered by trusted Vue components—never raw HTML or `<script>` tags.

## 4. Lifecycle & Failure Containment

1. **Install / Trust Gate:** Verify SHA-256 checksum and display requested capabilities to the user before enabling.
2. **Health & Budget Accounting:** Track per-extension memory/CPU and timeouts inside `runtime::collect_runtime_budget`.
3. **Fault Isolation:** Crashing or timing out an extension marks it `Degraded` without affecting Monaco editing, PTY terminals, or SSH connections.
