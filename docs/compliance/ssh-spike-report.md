# Disposable Linux SSH Host-Key & Metrics Spike Report (Phase 0B / `SSH-01`, `OBS-01`)

- **Spike Date:** 2026-11-26
- **Script:** [../../scripts/spike_ssh_docker.mjs](../../scripts/spike_ssh_docker.mjs)
- **Rust Module:** [../../src-tauri/src/ssh/](../../src-tauri/src/ssh/)
- **Target Environment:** Disposable local Linux container (`alpine:3.21` running `openssh-server` on `127.0.0.1:<ephemeral_port>` under Docker `29.8.2 aarch64` via OrbStack, ephemeral Ed25519 client keypair generated in `/tmp`). **Zero real hosts or personal SSH keys accessed.**

## Hardened SSH Arguments Verified

Implemented in [../../src-tauri/src/ssh/client.rs](../../src-tauri/src/ssh/client.rs):
- `-F /dev/null` (ignores ambient user `~/.ssh/config` side effects during structured collection)
- `-o BatchMode=yes`
- `-o StrictHostKeyChecking=yes`
- `-o UserKnownHostsFile=<isolated_known_hosts>`
- `-o ForwardAgent=no` and `-o ClearAllForwardings=yes`
- Strict pre-validation rejecting leading `-` flags, whitespace, NUL bytes, and shell metacharacters in `host` / `username` / `port`, plus `--` separator before `<user>@<host>`.

## Observed Disposable Container Test Results

| Check | Expected Behavior | Observed Result |
|---|---|---|
| 1. Unknown Host Connection | Reject when `known_hosts` has no entry for `[127.0.0.1]:<port>` | **PASSED (`unknownHostRejected: true`)** — `/usr/bin/ssh` exited non-zero (`Host key verification failed`) |
| 2. Fingerprint Inspection & First-Use Pin | Capture SHA-256 host fingerprint (`ssh-keygen -lf -`), pin explicitly, collect bounded `/proc` metrics (`LINUX_READONLY_METRICS_CMD`) | **PASSED (`metricsSampled: true`)** — Observed fingerprint `256 SHA256:Y39MJZwtKFN068k7RzrQmTyFZfjf7uAQgJmCqZyaJd4 [127.0.0.1]:32768 (ED25519)`; sampled `/proc/stat` delta, `MemTotal: 12303448 kB`, `MemAvailable: 11007024 kB`, `MemFree: 10856648 kB`, `/proc/uptime`, and `df -P -k` |
| 3. Changed Host Key (MITM Simulation) | Regenerate `/etc/ssh/ssh_host_*` and reload `sshd` (`kill -HUP 1`), retry `/usr/bin/ssh` against previously pinned `known_hosts` | **PASSED (`changedKeyRejected: true`)** — Blocked with `REMOTE HOST IDENTIFICATION HAS CHANGED!` |
| 4. Container & Temp Key Cleanup | Remove container (`docker rm -f`) and ephemeral temp directory | **PASSED (`cleanupVerified: true`)** — `docker ps -a` returned empty |
