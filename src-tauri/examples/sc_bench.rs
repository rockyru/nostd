//! SC-17 benchmark harness (CE §14, spec-driven §17). Not shipped.
//!
//! ```bash
//! cd src-tauri
//! cargo run --release --example sc_bench -- ../docs/benchmarks/sc17-raw.csv
//! ```
//!
//! Generates deterministic synthetic fixtures in a temporary directory
//! (small ≈ 200 files, medium ≈ 3,000 files, an API/frontend pair) plus the
//! hand-made `tests/fixtures/context/repo`, and measures cold and
//! incremental indexing, peak RSS of the indexing process (a child process
//! per run, `getrusage`), `context.db` size, warm `context_retrieve`
//! latency and quality over `tests/fixtures/context/sc17_queries.json`,
//! index cancellation latency and spec list latency at 1,000 specs.
//! Writes raw rows as CSV: `metric,fixture,iteration,value,unit`.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

use nostd_desktop_lib::context::retrieve::{
    ContextPurpose, ContextRequest, ContextStrategy, EvidenceKind, RetrievalRoot,
};
use nostd_desktop_lib::context::{ContextService, RootRef};
use nostd_desktop_lib::specs::{create_spec, list_specs};
use nostd_desktop_lib::storage::{SpecListFilter, StorageService};

const WARM_ROUNDS: usize = 5;
const COLD_RUNS: usize = 3;
const EDIT_RUNS: usize = 3;
const CANCEL_RUNS: usize = 5;
const SPEC_COUNT: usize = 1_000;
const SPEC_LIST_RUNS: usize = 30;
const SPEC_PAGE: u32 = 100; // the Specs store page size
const WAIT: Duration = Duration::from_secs(900);

#[derive(serde::Deserialize, Clone)]
struct Labelled {
    fixture: String,
    repo: String,
    split: String,
    query: String,
    expected: Vec<String>,
    #[serde(default)]
    anchor: Option<Anchor>,
}

#[derive(serde::Deserialize, Clone)]
struct Anchor {
    terms: Vec<String>,
}

struct Csv {
    rows: Vec<String>,
}

impl Csv {
    fn push(&mut self, metric: &str, fixture: &str, iter: usize, value: f64, unit: &str) {
        self.rows
            .push(format!("{metric},{fixture},{iter},{value:.3},{unit}"));
    }
}

// ---------------------------------------------------------------- fixtures

struct Lcg(u64);
impl Lcg {
    fn next(&mut self) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        self.0 >> 33
    }
    fn pick<'a>(&mut self, v: &[&'a str]) -> &'a str {
        v[(self.next() as usize) % v.len()]
    }
}

const VOCAB: &[&str] = &[
    "value",
    "record",
    "buffer",
    "config",
    "handle",
    "state",
    "item",
    "entry",
    "count",
    "result",
    "input",
    "output",
    "cache",
    "queue",
    "event",
    "field",
    "node",
    "graph",
    "path",
    "key",
    "map",
    "list",
    "store",
    "load",
    "save",
    "parse",
    "format",
    "build",
    "apply",
    "check",
    "update",
    "reset",
    "merge",
    "split",
    "sort",
    "filter",
    "limit",
    "offset",
    "range",
    "level",
    "scope",
    "frame",
    "block",
    "chunk_size",
    "worker",
    "task",
    "job",
    "slot",
    "mode",
    "flag_bits",
    "group",
    "owner",
    "label_text",
    "status",
    "error",
    "retry",
    "timeout",
    "client",
    "server",
    "request",
    "response",
    "header",
    "payload",
    "stream",
    "socket",
    "codec",
    "digest_len",
    "metric",
    "sample",
    "window",
    "bucket",
    "policy",
    "rule",
    "token_len",
    "context",
    "module",
    "factory",
];

fn ext_of(i: usize) -> &'static str {
    ["rs", "ts", "md", "py"][i % 4]
}

fn filler(rng: &mut Lcg, lines: usize, ext: &str) -> String {
    let mut s = String::new();
    for _ in 0..lines {
        let (a, b, c, d) = (
            rng.pick(VOCAB),
            rng.pick(VOCAB),
            rng.pick(VOCAB),
            rng.pick(VOCAB),
        );
        let n = rng.next() % 1000;
        let line = match ext {
            "rs" => format!("pub fn {a}_{b}(x: u32) -> u32 {{ x + {n} }} // {c} {d}\n"),
            "ts" => format!(
                "export function {a}{b}(x: number): number {{ return x + {n}; }} // {c} {d}\n"
            ),
            "py" => format!("def {a}_{b}(x):\n    return x + {n}  # {c} {d}\n"),
            _ => format!("The {a} {b} uses the {c} {d} ({n}).\n"),
        };
        s.push_str(&line);
    }
    s
}

fn write(root: &Path, rel: &str, body: &str) {
    let p = root.join(rel);
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, body).unwrap();
}

/// `files` filler files plus, per labelled anchor, the anchor file and
/// three distractors sharing some of its terms.
fn gen_repo(root: &Path, files: usize, seed: u64, anchors: &[&Labelled]) -> usize {
    let mut rng = Lcg(seed);
    let mut n = 0;
    for i in 0..files {
        let ext = ext_of(i);
        let lines = 30 + (rng.next() % 40) as usize;
        let rel = format!("src/mod{:02}/{}_{i}.{ext}", i % 40, rng.pick(VOCAB));
        write(root, &rel, &filler(&mut rng, lines, ext));
        n += 1;
    }
    write(
        root,
        "README.md",
        "# Synthetic fixture\n\nGenerated by sc_bench.\n",
    );
    n += 1;
    for (k, q) in anchors.iter().enumerate() {
        let t = &q.anchor.as_ref().expect("anchor").terms;
        let (a, b, v) = (&t[0], &t[1], &t[2]);
        let rel = &q.expected[0];
        let ext = rel.rsplit('.').next().unwrap();
        let mut body = match ext {
            "rs" => format!(
                "/// {v} the {a} {b}.\npub fn {v}_{a}_{b}(items: &[u32]) -> u32 {{\n    // each {a} is checked against the {b}\n    items.iter().sum()\n}}\n"
            ),
            _ => format!(
                "/** {v} the {a} {b}. */\nexport function {v}{a}{b}(items: number[]): number {{\n  // each {a} is checked against the {b}\n  return items.reduce((s, x) => s + x, 0);\n}}\n"
            ),
        };
        body.push_str(&filler(&mut rng, 25, ext));
        write(root, rel, &body);
        // Distractors: one term each, and a test naming both.
        let m = k % 40;
        write(
            root,
            &format!("src/mod{m:02}/{a}_notes.md"),
            &format!(
                "Notes on {a} handling and {v}.\n{}",
                filler(&mut rng, 20, "md")
            ),
        );
        write(
            root,
            &format!("src/mod{m:02}/{b}_util.rs"),
            &format!("// {b} helpers\n{}", filler(&mut rng, 20, "rs")),
        );
        write(
            root,
            &format!("tests/{a}_{b}_spec.ts"),
            &format!("// {a} {b} fixtures\n{}", filler(&mut rng, 20, "ts")),
        );
        n += 4;
    }
    n
}

// ---------------------------------------------------------------- helpers

fn percentile(v: &[f64], p: f64) -> f64 {
    if v.is_empty() {
        return f64::NAN;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    let rank = ((p / 100.0) * s.len() as f64).ceil().max(1.0) as usize;
    s[rank.min(s.len()) - 1]
}

fn peak_rss_bytes() -> u64 {
    let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
    if unsafe { libc::getrusage(libc::RUSAGE_SELF, &mut usage) } != 0 {
        return 0;
    }
    if cfg!(target_os = "macos") {
        usage.ru_maxrss.max(0) as u64
    } else {
        (usage.ru_maxrss.max(0) as u64) * 1024
    }
}

fn roots_for(dirs: &[(String, PathBuf)]) -> Vec<RootRef> {
    dirs.iter()
        .map(|(id, p)| RootRef {
            workspace_id: "bench".into(),
            repo_id: id.clone(),
            canonical_root: p.clone(),
        })
        .collect()
}

fn index_all(svc: &ContextService, roots: &[RootRef], force: bool) -> (f64, String) {
    for r in roots {
        svc.set_enabled(r, true).unwrap();
    }
    let t = Instant::now();
    let op = svc.start(roots, force).unwrap();
    assert!(svc.wait_idle(WAIT), "index timed out");
    (t.elapsed().as_secs_f64() * 1000.0, op)
}

fn db_bytes(db: &Path) -> u64 {
    ["", "-wal", "-shm"]
        .iter()
        .map(|s| {
            let mut p = db.as_os_str().to_owned();
            p.push(s);
            fs::metadata(PathBuf::from(p)).map(|m| m.len()).unwrap_or(0)
        })
        .sum()
}

/// Child mode: one cold index in a fresh process; prints `ms rss`.
fn child_index(db: &Path, spec: &str) {
    let dirs: Vec<(String, PathBuf)> = spec
        .split(',')
        .map(|kv| {
            let (k, v) = kv.split_once('=').unwrap();
            (k.to_string(), PathBuf::from(v))
        })
        .collect();
    let svc = ContextService::open(db, Arc::new(|_| {}));
    let (ms, _) = index_all(&svc, &roots_for(&dirs), false);
    svc.db().checkpoint().unwrap();
    svc.shutdown();
    println!("{ms:.3} {}", peak_rss_bytes());
}

fn run_child(args: &[String]) -> (f64, u64) {
    let out = Command::new(std::env::current_exe().unwrap())
        .args(args)
        .output()
        .unwrap();
    assert!(
        out.status.success(),
        "{}",
        String::from_utf8_lossy(&out.stderr)
    );
    let text = String::from_utf8_lossy(&out.stdout);
    let mut it = text.split_whitespace();
    (
        it.next().unwrap().parse().unwrap(),
        it.next().unwrap().parse().unwrap(),
    )
}

struct Quality {
    recall5: f64,
    precision5: f64,
    mrr: f64,
}

fn evaluate(
    svc: &ContextService,
    dirs: &[(String, PathBuf)],
    queries: &[&Labelled],
    csv: &mut Csv,
    fixture: &str,
) -> Quality {
    let roots: Vec<RetrievalRoot> = dirs
        .iter()
        .map(|(id, p)| RetrievalRoot {
            repo_id: id.clone(),
            canonical_root: p.clone(),
            ..Default::default()
        })
        .collect();
    let ids: Vec<String> = dirs.iter().map(|(id, _)| id.clone()).collect();
    let req = |q: &str| ContextRequest {
        workspace_id: "bench".into(),
        repo_ids: ids.clone(),
        task_id: None,
        purpose: ContextPurpose::Research,
        query: q.to_string(),
        budget_tokens: None,
        strategy: ContextStrategy::Balanced,
        explicit_paths: Vec::new(),
        include_diff: false,
        op_id: None,
    };
    // Warm-up pass (not recorded).
    for q in queries {
        svc.retrieve(&roots, &req(&q.query)).unwrap();
    }
    let (mut hit5, mut rel5, mut rr) = (0usize, 0usize, 0f64);
    let mut lat = Vec::new();
    for round in 0..WARM_ROUNDS {
        for (qi, q) in queries.iter().enumerate() {
            let t = Instant::now();
            let m = svc.retrieve(&roots, &req(&q.query)).unwrap();
            let ms = t.elapsed().as_secs_f64() * 1000.0;
            lat.push(ms);
            csv.push("retrieve_ms", fixture, round * queries.len() + qi, ms, "ms");
            if round > 0 {
                continue;
            }
            let mut ranked: Vec<String> = Vec::new();
            for e in &m.body.evidence {
                if e.kind == EvidenceKind::Instruction {
                    continue;
                }
                let key = if dirs.len() > 1 {
                    format!("{}:{}", e.repo_id, e.relative_path)
                } else {
                    e.relative_path.clone()
                };
                if !ranked.contains(&key) {
                    ranked.push(key);
                }
            }
            let expected: Vec<String> = q
                .expected
                .iter()
                .map(|p| {
                    if dirs.len() > 1 {
                        format!("{}:{p}", q.repo)
                    } else {
                        p.clone()
                    }
                })
                .collect();
            let pos = ranked.iter().position(|p| expected.contains(p));
            if pos.is_some_and(|r| r < 5) {
                hit5 += 1;
            }
            rel5 += ranked
                .iter()
                .take(5)
                .filter(|p| expected.contains(p))
                .count();
            if let Some(r) = pos {
                rr += 1.0 / (r as f64 + 1.0);
            }
            csv.push(
                "rank",
                fixture,
                qi,
                pos.map(|r| r as f64 + 1.0).unwrap_or(0.0),
                "rank (0 = not found)",
            );
        }
    }
    let n = queries.len() as f64;
    let qlt = Quality {
        recall5: hit5 as f64 / n,
        precision5: rel5 as f64 / (5.0 * n),
        mrr: rr / n,
    };
    csv.push("recall_at_5", fixture, 0, qlt.recall5, "ratio");
    csv.push("precision_at_5", fixture, 0, qlt.precision5, "ratio");
    csv.push("mrr", fixture, 0, qlt.mrr, "ratio");
    println!(
        "{fixture}: {} queries, recall@5 {:.3}, precision@5 {:.3}, MRR {:.3}, retrieve p50 {:.1} ms p95 {:.1} ms",
        queries.len(),
        qlt.recall5,
        qlt.precision5,
        qlt.mrr,
        percentile(&lat, 50.0),
        percentile(&lat, 95.0)
    );
    qlt
}

fn copy_dir(from: &Path, to: &Path) {
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            fs::create_dir_all(&target).unwrap();
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}

fn bench_fixture(
    csv: &mut Csv,
    tmp: &Path,
    fixture: &str,
    dirs: &[(String, PathBuf)],
    queries: &[&Labelled],
    edits: bool,
) {
    let spec: String = dirs
        .iter()
        .map(|(k, p)| format!("{k}={}", p.display()))
        .collect::<Vec<_>>()
        .join(",");
    let mut db = PathBuf::new();
    for run in 0..COLD_RUNS {
        db = tmp.join(format!("{fixture}-{run}.db"));
        let (ms, rss) = run_child(&[
            "--child-index".into(),
            db.display().to_string(),
            spec.clone(),
        ]);
        csv.push("cold_index_ms", fixture, run, ms, "ms");
        csv.push(
            "index_peak_rss_mib",
            fixture,
            run,
            rss as f64 / 1_048_576.0,
            "MiB",
        );
    }
    let svc = ContextService::open(&db, Arc::new(|_| {}));
    let roots = roots_for(dirs);
    let (files, chunks) = roots.iter().fold((0, 0), |acc, r| {
        let row = svc.db().root("bench", &r.repo_id).unwrap().unwrap();
        let (f, c) = svc.db().counts(row.id).unwrap();
        (acc.0 + f, acc.1 + c)
    });
    csv.push("indexed_files", fixture, 0, files as f64, "files");
    csv.push("indexed_chunks", fixture, 0, chunks as f64, "chunks");
    if edits {
        let mut rng = Lcg(99);
        for run in 0..EDIT_RUNS {
            let root = &dirs[0].1;
            let mut touched = 0;
            for i in 0..10 {
                let idx = (i * 37 + run * 11) % 200;
                let ext = ext_of(idx);
                let entries: Vec<PathBuf> =
                    fs::read_dir(root.join(format!("src/mod{:02}", idx % 40)))
                        .unwrap()
                        .filter_map(|e| e.ok().map(|e| e.path()))
                        .filter(|p| p.extension().is_some_and(|e| e == ext))
                        .collect();
                if let Some(p) = entries.get(i % entries.len().max(1)) {
                    let mut f = fs::OpenOptions::new().append(true).open(p).unwrap();
                    f.write_all(filler(&mut rng, 3, ext).as_bytes()).unwrap();
                    touched += 1;
                }
            }
            assert_eq!(touched, 10);
            let (ms, _) = index_all(&svc, &roots, false);
            csv.push("incremental_10_edits_ms", fixture, run, ms, "ms");
        }
    }
    svc.db().checkpoint().unwrap();
    csv.push(
        "context_db_mib",
        fixture,
        0,
        db_bytes(&db) as f64 / 1_048_576.0,
        "MiB",
    );
    evaluate(&svc, dirs, queries, csv, fixture);
    svc.shutdown();
}

fn bench_cancel(csv: &mut Csv, tmp: &Path, dirs: &[(String, PathBuf)]) {
    for run in 0..CANCEL_RUNS {
        let db = tmp.join(format!("cancel-{run}.db"));
        let svc = ContextService::open(&db, Arc::new(|_| {}));
        let roots = roots_for(dirs);
        for r in &roots {
            svc.set_enabled(r, true).unwrap();
        }
        let op = svc.start(&roots, false).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let t = Instant::now();
        let was = svc.cancel(&op);
        assert!(svc.wait_idle(WAIT));
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        csv.push(
            "cancel_to_idle_ms",
            "medium",
            run,
            ms,
            if was { "ms" } else { "ms (already done)" },
        );
        svc.shutdown();
    }
}

fn git(dir: &Path, args: &[&str]) {
    let ok = Command::new("git")
        .current_dir(dir)
        .args([
            "-c",
            "user.name=bench",
            "-c",
            "user.email=bench@nostd.local",
            "-c",
            "commit.gpgsign=false",
        ])
        .args(args)
        .output()
        .unwrap()
        .status
        .success();
    assert!(ok);
}

fn bench_spec_list(csv: &mut Csv, tmp: &Path) {
    let root = tmp.join("specs-repo");
    fs::create_dir_all(&root).unwrap();
    fs::write(root.join("README.md"), "specs\n").unwrap();
    git(&root, &["init", "-q"]);
    let storage = StorageService::open_path(&tmp.join("specs-nostd.db")).unwrap();
    let g = storage.create_workspace_group("Bench").unwrap();
    let g = storage
        .add_repo_to_workspace_group(&g.id, root.to_str().unwrap(), "specs")
        .unwrap();
    let repo = g.repos[0].workspace_id.clone();
    let t = Instant::now();
    for i in 0..SPEC_COUNT {
        create_spec(&storage, &g.id, &repo, &format!("Generated spec {i:04}")).unwrap();
    }
    csv.push(
        "spec_create_1000_ms",
        "specs",
        0,
        t.elapsed().as_secs_f64() * 1000.0,
        "ms",
    );
    let filter = SpecListFilter::default();
    let first = list_specs(&storage, &g.id, &filter, Some(SPEC_PAGE), Some(0)).unwrap();
    assert_eq!(first.total, SPEC_COUNT as u64, "spec total");
    let mut lat = Vec::new();
    for run in 0..SPEC_LIST_RUNS {
        let t = Instant::now();
        let page = list_specs(&storage, &g.id, &filter, Some(SPEC_PAGE), Some(0)).unwrap();
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        assert_eq!(page.specs.len(), SPEC_PAGE as usize);
        lat.push(ms);
        csv.push("spec_list_page_ms", "specs", run, ms, "ms");
    }
    println!(
        "spec list ({SPEC_COUNT} specs, page {SPEC_PAGE}): p50 {:.1} ms p95 {:.1} ms",
        percentile(&lat, 50.0),
        percentile(&lat, 95.0)
    );
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("--child-index") {
        child_index(Path::new(&args[1]), &args[2]);
        return;
    }
    if args.first().map(String::as_str) == Some("--child-baseline") {
        let tmp = tempfile::tempdir().unwrap();
        let svc = ContextService::open(&tmp.path().join("c.db"), Arc::new(|_| {}));
        svc.shutdown();
        println!("0 {}", peak_rss_bytes());
        return;
    }
    let out = PathBuf::from(
        args.first()
            .cloned()
            .unwrap_or_else(|| "sc17-raw.csv".into()),
    );
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR"));
    let all: Vec<Labelled> = serde_json::from_str(
        &fs::read_to_string(manifest.join("tests/fixtures/context/sc17_queries.json")).unwrap(),
    )
    .unwrap();
    let tmp_dir = tempfile::tempdir().unwrap();
    let tmp = fs::canonicalize(tmp_dir.path()).unwrap();
    let mut csv = Csv { rows: Vec::new() };
    let of = |f: &str| -> Vec<&Labelled> { all.iter().filter(|q| q.fixture == f).collect() };
    println!(
        "labelled queries: {} ({} tuning, {} evaluation)",
        all.len(),
        all.iter().filter(|q| q.split == "tuning").count(),
        all.iter().filter(|q| q.split == "evaluation").count()
    );

    let (_, base_rss) = run_child(&["--child-baseline".into()]);
    csv.push(
        "baseline_process_rss_mib",
        "none",
        0,
        base_rss as f64 / 1_048_576.0,
        "MiB",
    );

    // Hand-made fixture (the SC-08 tuning set).
    let hand = tmp.join("handmade");
    fs::create_dir_all(&hand).unwrap();
    copy_dir(&manifest.join("tests/fixtures/context/repo"), &hand);
    bench_fixture(
        &mut csv,
        &tmp,
        "handmade",
        &[("repo".into(), hand)],
        &of("handmade"),
        false,
    );

    let small = tmp.join("small");
    let n = gen_repo(&small, 160, 1, &of("small"));
    csv.push("fixture_files", "small", 0, n as f64, "files");
    bench_fixture(
        &mut csv,
        &tmp,
        "small",
        &[("repo".into(), small)],
        &of("small"),
        true,
    );

    let medium = tmp.join("medium");
    let n = gen_repo(&medium, 2_900, 2, &of("medium"));
    csv.push("fixture_files", "medium", 0, n as f64, "files");
    bench_fixture(
        &mut csv,
        &tmp,
        "medium",
        &[("repo".into(), medium.clone())],
        &of("medium"),
        true,
    );
    bench_cancel(&mut csv, &tmp, &[("repo".into(), medium)]);

    let pair: Vec<&Labelled> = of("pair");
    let api_q: Vec<&Labelled> = pair.iter().copied().filter(|q| q.repo == "api").collect();
    let web_q: Vec<&Labelled> = pair.iter().copied().filter(|q| q.repo == "web").collect();
    let api = tmp.join("api");
    let web = tmp.join("web");
    let n = gen_repo(&api, 400, 3, &api_q) + gen_repo(&web, 400, 4, &web_q);
    csv.push("fixture_files", "pair", 0, n as f64, "files");
    bench_fixture(
        &mut csv,
        &tmp,
        "pair",
        &[("api".into(), api), ("web".into(), web)],
        &pair,
        false,
    );

    bench_spec_list(&mut csv, &tmp);

    let mut f = fs::File::create(&out).unwrap();
    writeln!(f, "metric,fixture,iteration,value,unit").unwrap();
    for r in &csv.rows {
        writeln!(f, "{r}").unwrap();
    }
    println!("wrote {} rows to {}", csv.rows.len(), out.display());
}
