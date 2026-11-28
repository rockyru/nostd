# Performance Benchmarks

This directory stores raw CSV/JSON measurements and methodology reports per [MASTER_PLAN.md](../MASTER_PLAN.md) Section 8.

- `phase0a-baseline.csv`: Raw Phase 0A process-tree RSS and launch-readiness measurements (`nostd.app` vs clean Visual Studio Code).
- `phase0a-report.md`: Phase 0A Apple Silicon benchmark methodology, caveats, summary statistics, and Go/No-Go assessment.
- `phase8-report.md`: Phase 8 frontend bundle split, runtime budget, and resource-guard notes.
- `perf02-active-multihost.csv`: Raw `PERF-02` active-workspace (`nostd.app` vs clean VS Code), 3-host concurrent Alpine SSH/SFTP, and 1–2 concurrent fake ACP agent measurements.
- `perf02-summary.json`: Structured `PERF-02` summary statistics, environment metadata, and `/usr/bin/footprint` sample.
- `perf02-report.md`: `PERF-02` active-workspace, multi-host SSH/SFTP, and concurrent agent benchmark report and caveats.
- `sc17-raw.csv`: Raw SC-17 context index, retrieval, cancellation and spec list measurements (`cargo run --release --example sc_bench`).
- `sc17-report.md`: SC-17 method, results against the CE/SDD proposed targets, caveats, and the not-yet-run agent outcome protocol.
