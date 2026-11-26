## Summary

- What changed and why?

## Phase / Ticket

- Phase:
- Ticket:

## Verification

- [ ] `pnpm typecheck && pnpm lint && pnpm test && pnpm build`
- [ ] `cargo fmt --manifest-path src-tauri/Cargo.toml --all -- --check`
- [ ] `cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings`
- [ ] `cargo test --manifest-path src-tauri/Cargo.toml`

## Security & Compliance Checklist

- [ ] No credentials, private keys, or unredacted provider logs committed
- [ ] No generic `execute(command)` IPC or arbitrary shell interpolation introduced
- [ ] Workspace paths canonicalized and checked against traversal/symlinks
