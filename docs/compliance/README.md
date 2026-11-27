# Compliance & License Records

This directory stores dated provider compliance decisions, spike verifications, open-source license audits, and pre-public release checks for `nostd`.

- [oss-reference-audit.md](oss-reference-audit.md): Focused 4-repository architecture & license audit (`zed`, `lapce`, `tabby`, `beszel`).
- [dependency-licenses.md](dependency-licenses.md): Cargo/npm license policy and audit summary (0 GPL/AGPL/SSPL or unknown licenses).
- [sbom.cdx.json](sbom.cdx.json): Deterministic CycloneDX 1.5 SBOM generated and verified by `scripts/generate_sbom.py --check`.
- [provider-ledger.md](provider-ledger.md): Provider CLI inventory, ACP v1 / Codex App Server smoke records, Ollama & opt-in API key policy, and zero-silent-fallback rules.
- [codex-app-server-smoke.json](codex-app-server-smoke.json): Redacted read-only `codex app-server` handshake smoke output.
- [ssh-spike-report.md](ssh-spike-report.md) & [phase2-ssh-sftp-report.md](phase2-ssh-sftp-report.md): Disposable Linux container SSH host-key pinning, MITM block, and SFTP checks.
- [github-spike-report.md](github-spike-report.md) & [phase3-github-report.md](phase3-github-report.md): Private repo read-only API, ETag `304`, rate-limit, and redacted Actions log checks.
- [phase5-cicd-rollback-runbook.md](phase5-cicd-rollback-runbook.md): CI/CD production environment gates and tested rollback procedure.
- [phase6-infrastructure-safety.md](phase6-infrastructure-safety.md) & [phase7-ai-diagnostics-safety.md](phase7-ai-diagnostics-safety.md): Infrastructure backup/audit gates and sanitized AI log attachment rules.
- [source-release-audit.md](source-release-audit.md): Source-only open-source policy, git-history secret/PII audit, and pre-public visibility flip checklist.
