# Phase 6 — Advanced Infrastructure Safety & Backup Policy

- **Read-only defaults:** `infra_get_snapshot` and `infra_get_logs` execute strictly read-only inspection commands (`systemctl list-units`, `nginx -t`, `certbot certificates`, `docker ps -a`, `crontab -l`, database version probes, `ufw status numbered`, `journalctl -n`, `docker logs --tail`) with bounded output and timeouts.
- **Operation-specific permissions:** Every mutating operation (`systemd` start/restart/stop, `nginx` validate+reload, `ssl` renew, `docker` lifecycle/remove, `firewall` allow/deny) requires `approvedByUser: true`.
- **Production & destructive gates:** Targets in `production` additionally require `productionConfirmed: true`. Destructive operations (`systemd:stop`, `docker:stop`, `docker:remove`, `firewall:deny`) additionally require `destructiveConfirmed: true`.
- **Backups & validation before reload:** `nginx:validate_reload` backs up `/etc/nginx/nginx.conf` to `/etc/nginx/nginx.conf.bak.<ts>` and runs `nginx -t` before `systemctl reload nginx`, aborting on syntax failure. Firewall rule updates snapshot `ufw status numbered` to `/tmp/ufw-rules.bak.<ts>` first.
- **Audit trail:** All infrastructure mutations (succeeded or failed) are persisted in SQLite (`infra_audit_logs`, migration v5).
