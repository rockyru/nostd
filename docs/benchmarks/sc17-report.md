# SC-17 benchmarks: context index, retrieval and spec list

Raw data: [`sc17-raw.csv`](sc17-raw.csv) (400 rows, `metric,fixture,iteration,value,unit`).
Harness: [`src-tauri/examples/sc_bench.rs`](../../src-tauri/examples/sc_bench.rs).
Labelled queries: [`src-tauri/tests/fixtures/context/sc17_queries.json`](../../src-tauri/tests/fixtures/context/sc17_queries.json).

## Environment

| | |
|---|---|
| Hardware | Apple M5 Pro, 15 cores, 24 GiB RAM |
| OS | macOS 27.0.1 |
| Toolchain | rustc 1.100.0, `--release` profile (`cargo run --release --example sc_bench`) |
| Commit | `bb602ac` (SC-16) with the SC-17 harness in the working tree. The only later engine change is the SC-17 search-snippet secret check, which is not on any measured path. |
| File lister | ripgrep 15.2.0 (`/opt/homebrew/bin/rg`, the app's allowlisted path) |
| Date | 2026-11-28, one run on a machine doing nothing else of note |

## Method

- **Fixtures** are generated deterministically (fixed LCG seeds) in a temp
  directory on each run:
  - small: 201 files
  - medium: 2,981 files
  - pair: an `api` and a `web` repository, 826 files together
  - handmade: the hand-written 10-file `tests/fixtures/context/repo`
  Each labelled concept gets one anchor file and three distractors that
  share some of its terms. Filler files use a shared 80-word vocabulary.
  The fixtures are not Git repositories.
- **Cold index**: a fresh child process opens a new `context.db`, indexes
  every root with the default 2 workers, then checkpoints. 3 runs. "Cold"
  means a fresh process and database. The OS page cache is warm, because
  the files were just written.
- **Peak RSS**: `getrusage(RUSAGE_SELF).ru_maxrss` of that child process,
  the same call the runtime budget code uses. It includes the process
  baseline: a child that only opens an empty index peaks at 10.5 MiB.
- **Incremental**: 10 existing files get appended text, then a reconcile
  scan runs (`start`, not a rebuild) until idle. 3 runs, small and medium.
- **Warm retrieval**: `ContextService::retrieve` (the `context_retrieve`
  path, including package persistence), balanced strategy, default
  budget. One unrecorded warm-up pass, then 5 recorded passes over the
  fixture's queries.
- **Quality**: from the first recorded pass. Evidence is ranked in package
  order, instructions are dropped, and each distinct path counts once (for
  the pair, `repo:path`).
  - recall@5: share of queries with an expected file in the top 5.
  - precision@5: relevant results in the top 5, divided by 5. Every query
    has exactly one relevant file, so 0.200 is the maximum.
  - MRR: mean reciprocal rank.
- **Cancellation**: a fresh medium index is started, cancelled 100 ms
  later, and timed from `cancel()` until the queue is idle (the job has
  stopped). 5 runs.
- **Spec list**: one Git repository with 1,000 specs created through
  `create_spec`, then `list_specs` for the first page of 100 (the Specs
  store page size). This includes the on-disk sync `list_specs` does on
  every call. 30 runs after one warm-up.
- **Labelled set**: 51 queries.
  - **Tuning** (15): the hand-made SC-08 set, which informed the retrieval
    defaults.
  - **Evaluation** (36): generated for SC-17 (small 10, medium 20, pair 6).
    No parameter was changed after seeing them.

## Results

Medians, with p95 where there are enough samples. Per-iteration values are
in the CSV.

| Metric | handmade | small | medium | pair |
|---|---|---|---|---|
| Files indexed | 10 | 201 | 2,981 | 826 |
| Chunks | 10 | 216 | 3,329 | 930 |
| Cold index, median (min–max) | 24.0 ms (23.3–31.1) | 45.2 ms (35.0–45.3) | 356.4 ms (354.6–367.1) | 87.7 ms (80.4–96.6) |
| Incremental, 10 edits, median (max) | — | 23.2 ms (28.7) | 50.2 ms (60.6) | — |
| Peak RSS while indexing, median | 12.3 MiB | 14.2 MiB | 16.3 MiB | 16.5 MiB |
| `context.db` incl. WAL | 0.13 MiB | 1.24 MiB | 15.31 MiB | 4.32 MiB |
| Warm retrieve p50 / p95 | 16.6 / 17.2 ms | 17.8 / 24.3 ms | 18.4 / 27.1 ms | 33.4 / 38.1 ms |
| Queries (split) | 15 (tuning) | 10 (eval) | 20 (eval) | 6 (eval) |
| recall@5 | 0.933 | 1.000 | 1.000 | 1.000 |
| precision@5 (max 0.200) | 0.187 | 0.200 | 0.200 | 0.200 |
| MRR | 0.867 | 0.850 | 0.775 | 1.000 |

The evaluation split as a whole (36 queries) has recall@5 1.000 and MRR
0.833. The tuning split has recall@5 0.933 and MRR 0.867.

| Other | Median | p95 (or max) | Runs |
|---|---|---|---|
| Index cancellation, `cancel()` to idle (medium) | 1.8 ms | 10.8 ms (max of 5) | 5 |
| Spec list, first page of 100 at 1,000 specs | 29.4 ms | 30.8 ms | 30 |
| Creating 1,000 specs (setup, one run) | 23.3 s | — | 1 |

## Against the proposed targets

| Target (source) | Measured | Verdict |
|---|---|---|
| Warm retrieval p95 < 500 ms on a medium fixture (CE §14) | 27.1 ms (medium, 2,981 files) | met |
| Cancellation acknowledgement < 250 ms (CE §14) | max of 5 runs 10.8 ms | met |
| Index worker concurrency configurable, default 2 (CE §14) | default 2 used. Not configurable from the UI. | default met; configurability not measured |
| Storage bounded, 512 MiB per root (CE §14) | 15.3 MiB at 2,981 files | within the cap. The cap itself was not exercised. |
| Spec list 150 ms p95 at 1,000 specs (SDD §17) | 30.8 ms | met |
| Cold indexing (CE §14: measured separately, no target) | 356 ms for 2,981 files | no target |
| Retrieval quality (CE §14: thresholds only after a baseline) | above | baseline recorded, no threshold set |

## Caveats and negative results

- **The synthetic fixtures are easy.** Every evaluation query shares exact
  words with its anchor file. That is why recall@5 saturates at 1.000.
  They measure ranking among distractors that share terms, not semantic
  understanding. Paraphrased queries would score lower. The tuning set,
  which has some paraphrase, already misses one query of 15 (recall@5
  0.933).
- **MRR drops on medium (0.775).** The anchor is at rank 2 for 9 of 20
  queries; one other file ranks first. The harness does not record which
  file that is, but the likely ones are the distractors built to share
  its terms. Small: 3 of 10 at rank 2. Handmade: 2 at rank 2 and 1 not in
  the package (rank columns in the CSV).
- **Cancellation** is measured from the call until the job stops. The
  worker checks the flag per file, so a very large single file would
  delay it.
- The page cache was warm for the cold index runs. A first index after a
  reboot will be slower.
- One machine, one run of the whole harness. The numbers are not
  representative of slower disks or Linux and Windows.
- No large (≥ 10k files) fixture was run.

## Not run: provider and agent outcomes

No claim is made about provider token savings or agent outcomes, because
those benchmarks need real provider runs with the owner's consent. Status:
**not run**.

Protocol for later (CE §14):

1. Fix 10+ tasks on pinned commits of the fixtures and of one real
   repository, with separate tuning and evaluation tasks.
2. Run each task with the same provider, model and version, and the same
   permissions, instructions and time limit: once native (no nostd
   context) and once with a nostd package attached. At least 3 trials
   each, with cache state recorded.
3. Record:
   - provider-reported input, output and cache tokens
   - redundant file reads
   - time to a correct solution
   - test pass rate
   - defects found by an independent review
   - task success
   - cost where observable
   - CPU and RSS of nostd
4. Report medians and spread, including tasks where context made the
   result worse. Do not count excluded candidate tokens as provider
   savings.
