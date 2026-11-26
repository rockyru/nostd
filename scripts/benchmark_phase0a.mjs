import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const REPO_ROOT = process.cwd();
const NOSTD_BIN = path.join(
  REPO_ROOT,
  'src-tauri/target/release/bundle/macos/nostd.app/Contents/MacOS/nostd-desktop',
);
const VSCODE_BIN = '/Applications/Visual Studio Code.app/Contents/MacOS/Code';
const VSCODE_PKG = '/Applications/Visual Studio Code.app/Contents/Resources/app/package.json';
const FIXTURE_DIR = path.join(REPO_ROOT, 'fixtures/sample-workspace');
const CSV_OUT = path.join(REPO_ROOT, 'docs/benchmarks/phase0a-baseline.csv');
const SUMMARY_OUT = path.join(REPO_ROOT, 'docs/benchmarks/phase0a-summary.json');
const RUNS = 5;

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

function getProcesses() {
  const raw = execFileSync('/bin/ps', ['-axo', 'pid=,ppid=,rss=,pcpu=,args='], {
    encoding: 'utf8',
    maxBuffer: 8 * 1024 * 1024,
  });
  const rows = [];
  for (const line of raw.split('\n')) {
    const trimmed = line.trim();
    if (!trimmed) continue;
    const match = trimmed.match(/^(\d+)\s+(\d+)\s+(\d+)\s+([\d.]+)\s+(.*)$/);
    if (!match) continue;
    rows.push({
      pid: Number(match[1]),
      ppid: Number(match[2]),
      rssKb: Number(match[3]),
      cpuPct: Number(match[4]),
      args: match[5],
    });
  }
  return rows;
}

function collectTree(processes, rootPid) {
  const byParent = new Map();
  const byPid = new Map();
  for (const p of processes) {
    byPid.set(p.pid, p);
    if (!byParent.has(p.ppid)) byParent.set(p.ppid, []);
    byParent.get(p.ppid).push(p);
  }
  const visited = new Set();
  const result = [];
  const queue = [rootPid];
  while (queue.length > 0) {
    const pid = queue.shift();
    if (visited.has(pid)) continue;
    visited.add(pid);
    const proc = byPid.get(pid);
    if (proc) {
      result.push(proc);
    }
    for (const child of byParent.get(pid) ?? []) {
      queue.push(child.pid);
    }
  }
  return result;
}

function webKitPidSet(processes) {
  return new Set(
    processes
      .filter((p) => p.args.includes('com.apple.WebKit.'))
      .map((p) => p.pid),
  );
}

function toMb(kb) {
  return Number((kb / 1024).toFixed(2));
}

function median(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const mid = Math.floor(sorted.length / 2);
  return sorted.length % 2 === 0
    ? Number(((sorted[mid - 1] + sorted[mid]) / 2).toFixed(2))
    : Number(sorted[mid].toFixed(2));
}

function range(values) {
  const sorted = [...values].sort((a, b) => a - b);
  return {
    min: Number(sorted[0].toFixed(2)),
    max: Number(sorted[sorted.length - 1].toFixed(2)),
  };
}

function tryFootprint(pid) {
  try {
    const out = execFileSync('/usr/bin/footprint', ['-p', String(pid)], {
      encoding: 'utf8',
      timeout: 5000,
    });
    return { ok: true, output: out.slice(0, 1200) };
  } catch (err) {
    return { ok: false, error: err instanceof Error ? err.message : String(err) };
  }
}

async function terminateTree(rootPid, marker) {
  const initialProcs = getProcesses();
  const tree = collectTree(initialProcs, rootPid);
  for (const p of tree.reverse()) {
    try {
      process.kill(p.pid, 'SIGTERM');
    } catch {
      // Ignore already exited
    }
  }

  const deadline = Date.now() + 3000;
  while (Date.now() < deadline) {
    const procs = getProcesses();
    const stillUp = procs.some(
      (p) => p.pid === rootPid || (marker && p.args.includes(marker)),
    );
    if (!stillUp) break;
    await sleep(100);
  }

  const survivors = getProcesses().filter(
    (p) => p.pid === rootPid || (marker && p.args.includes(marker)),
  );
  for (const p of survivors) {
    try {
      process.kill(p.pid, 'SIGKILL');
    } catch {
      // Ignore
    }
  }

  await sleep(1500);
  const finalLeftovers = getProcesses().filter(
    (p) => p.pid === rootPid || (marker && p.args.includes(marker)),
  );
  return finalLeftovers.length;
}

async function measureNostdRun(runIdx, repoCommit, nostdVersion) {
  const baselineWebKit = webKitPidSet(getProcesses());
  const startMs = performance.now();
  const child = spawn(NOSTD_BIN, [], {
    stdio: 'ignore',
    detached: false,
  });

  const rootPid = child.pid;
  let startupMs = 0;

  // Wait up to 8s until root process + at least one new WebKit helper is observable
  const pollDeadline = Date.now() + 8000;
  while (Date.now() < pollDeadline) {
    const procs = getProcesses();
    const hasRoot = procs.some((p) => p.pid === rootPid);
    const hasWebKit = procs.some(
      (p) => p.args.includes('com.apple.WebKit.') && !baselineWebKit.has(p.pid),
    );
    if (hasRoot && hasWebKit) {
      startupMs = Math.round(performance.now() - startMs);
      break;
    }
    await sleep(50);
  }
  if (startupMs === 0) {
    startupMs = Math.round(performance.now() - startMs);
  }

  await sleep(4500);

  const procs = getProcesses();
  const treeProcs = collectTree(procs, rootPid);
  const newWebKitProcs = procs.filter(
    (p) => p.args.includes('com.apple.WebKit.') && !baselineWebKit.has(p.pid),
  );

  const footprintSample = runIdx === 1 ? tryFootprint(rootPid) : null;

  const editorKb = treeProcs.reduce((sum, p) => sum + p.rssKb, 0);
  const webKitKb = newWebKitProcs.reduce((sum, p) => sum + p.rssKb, 0);
  const totalKb = editorKb + webKitKb;
  const totalCpu = [...treeProcs, ...newWebKitProcs]
    .reduce((sum, p) => sum + p.cpuPct, 0)
    .toFixed(1);

  const leftovers = await terminateTree(rootPid, 'nostd.app/Contents/MacOS/nostd-desktop');

  return {
    row: {
      editor: 'nostd',
      version: nostdVersion,
      repo_commit: repoCommit,
      scenario: 'idle-launch',
      run: runIdx,
      editor_rss_mb: toMb(editorKb),
      agent_rss_mb: 0,
      lsp_rss_mb: 0,
      browser_rss_mb: toMb(webKitKb),
      total_tree_rss_mb: toMb(totalKb),
      startup_ms: startupMs,
      cpu_pct: Number(totalCpu),
      notes: `tree_procs=${treeProcs.length};new_webkit_xpc_procs=${newWebKitProcs.length};orphan_after_quit=${leftovers}`,
    },
    footprintSample,
  };
}

async function measureVsCodeRun(runIdx, repoCommit, vscodeVersion) {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'nostd-vscode-bench-'));
  const userDataDir = path.join(tempRoot, 'user-data');
  const extDir = path.join(tempRoot, 'extensions');
  fs.mkdirSync(userDataDir, { recursive: true });
  fs.mkdirSync(extDir, { recursive: true });

  const startMs = performance.now();
  const child = spawn(
    VSCODE_BIN,
    [
      '--new-window',
      '--disable-workspace-trust',
      '--skip-release-notes',
      '--skip-welcome',
      `--user-data-dir=${userDataDir}`,
      `--extensions-dir=${extDir}`,
      FIXTURE_DIR,
    ],
    {
      stdio: 'ignore',
      detached: false,
    },
  );

  const rootPid = child.pid;
  let startupMs = 0;

  // Wait up to 12s until at least 3 child processes (renderer/gpu/utility/extHost) exist
  const pollDeadline = Date.now() + 12000;
  while (Date.now() < pollDeadline) {
    const procs = getProcesses();
    const tree = collectTree(procs, rootPid);
    if (tree.length >= 3) {
      startupMs = Math.round(performance.now() - startMs);
      break;
    }
    await sleep(50);
  }
  if (startupMs === 0) {
    startupMs = Math.round(performance.now() - startMs);
  }

  await sleep(4500);

  const procs = getProcesses();
  const treeProcs = collectTree(procs, rootPid);
  const isolatedHelperProcs = procs.filter(
    (p) => p.args.includes(userDataDir) && !treeProcs.some((t) => t.pid === p.pid),
  );
  const allProcs = [...treeProcs, ...isolatedHelperProcs];

  const totalKb = allProcs.reduce((sum, p) => sum + p.rssKb, 0);
  const totalCpu = allProcs.reduce((sum, p) => sum + p.cpuPct, 0).toFixed(1);

  const leftovers = await terminateTree(rootPid, userDataDir);
  fs.rmSync(tempRoot, { recursive: true, force: true });

  return {
    editor: 'vscode-clean',
    version: vscodeVersion,
    repo_commit: repoCommit,
    scenario: 'clean-profile-fixture',
    run: runIdx,
    editor_rss_mb: toMb(totalKb),
    agent_rss_mb: 0,
    lsp_rss_mb: 0,
    browser_rss_mb: 0,
    total_tree_rss_mb: toMb(totalKb),
    startup_ms: startupMs,
    cpu_pct: Number(totalCpu),
    notes: `all_procs=${allProcs.length};isolated_clean_profile=true;orphan_after_quit=${leftovers}`,
  };
}

async function main() {
  if (!fs.existsSync(NOSTD_BIN)) {
    throw new Error(`Missing nostd binary at ${NOSTD_BIN}`);
  }
  if (!fs.existsSync(VSCODE_BIN)) {
    throw new Error(`Missing VS Code binary at ${VSCODE_BIN}`);
  }

  const repoCommit = execFileSync('/usr/bin/git', ['rev-parse', '--short', 'HEAD'], {
    encoding: 'utf8',
  }).trim();
  const nostdPkg = JSON.parse(
    fs.readFileSync(path.join(REPO_ROOT, 'package.json'), 'utf8'),
  );
  const vscodePkg = JSON.parse(fs.readFileSync(VSCODE_PKG, 'utf8'));
  const nostdVersion = nostdPkg.version;
  const vscodeVersion = vscodePkg.version;

  const rows = [];
  let footprintSample = null;

  for (let i = 1; i <= RUNS; i += 1) {
    const res = await measureNostdRun(i, repoCommit, nostdVersion);
    rows.push(res.row);
    if (res.footprintSample) footprintSample = res.footprintSample;
    await sleep(1000);
  }

  for (let i = 1; i <= RUNS; i += 1) {
    const row = await measureVsCodeRun(i, repoCommit, vscodeVersion);
    rows.push(row);
    await sleep(1000);
  }

  const header =
    'editor,version,repo_commit,scenario,run,editor_rss_mb,agent_rss_mb,lsp_rss_mb,browser_rss_mb,total_tree_rss_mb,startup_ms,cpu_pct,notes';
  const csvLines = [
    header,
    ...rows.map((r) =>
      [
        r.editor,
        r.version,
        r.repo_commit,
        r.scenario,
        r.run,
        r.editor_rss_mb,
        r.agent_rss_mb,
        r.lsp_rss_mb,
        r.browser_rss_mb,
        r.total_tree_rss_mb,
        r.startup_ms,
        r.cpu_pct,
        `"${r.notes}"`,
      ].join(','),
    ),
  ];

  fs.mkdirSync(path.dirname(CSV_OUT), { recursive: true });
  fs.writeFileSync(CSV_OUT, `${csvLines.join('\n')}\n`, 'utf8');

  const nostdRows = rows.filter((r) => r.editor === 'nostd');
  const vscodeRows = rows.filter((r) => r.editor === 'vscode-clean');

  const summary = {
    repoCommit,
    nostdVersion,
    vscodeVersion,
    runs: RUNS,
    nostd: {
      totalTreeRssMb: {
        median: median(nostdRows.map((r) => r.total_tree_rss_mb)),
        ...range(nostdRows.map((r) => r.total_tree_rss_mb)),
      },
      editorOnlyRssMb: {
        median: median(nostdRows.map((r) => r.editor_rss_mb)),
        ...range(nostdRows.map((r) => r.editor_rss_mb)),
      },
      webKitXpcRssMb: {
        median: median(nostdRows.map((r) => r.browser_rss_mb)),
        ...range(nostdRows.map((r) => r.browser_rss_mb)),
      },
      startupMs: {
        median: median(nostdRows.map((r) => r.startup_ms)),
        ...range(nostdRows.map((r) => r.startup_ms)),
      },
    },
    vscodeClean: {
      totalTreeRssMb: {
        median: median(vscodeRows.map((r) => r.total_tree_rss_mb)),
        ...range(vscodeRows.map((r) => r.total_tree_rss_mb)),
      },
      startupMs: {
        median: median(vscodeRows.map((r) => r.startup_ms)),
        ...range(vscodeRows.map((r) => r.startup_ms)),
      },
    },
    footprintSample,
  };

  fs.writeFileSync(SUMMARY_OUT, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
  console.log(JSON.stringify(summary, null, 2));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
