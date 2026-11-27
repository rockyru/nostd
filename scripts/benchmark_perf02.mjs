import { execFile, execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { promisify } from 'node:util';

const execFileAsync = promisify(execFile);

const REPO_ROOT = process.cwd();
const NOSTD_APP = path.join(REPO_ROOT, 'src-tauri/target/release/bundle/macos/nostd.app');
const NOSTD_BIN = path.join(NOSTD_APP, 'Contents/MacOS/nostd-desktop');
const VSCODE_BIN = '/Applications/Visual Studio Code.app/Contents/MacOS/Code';
const VSCODE_PKG = '/Applications/Visual Studio Code.app/Contents/Resources/app/package.json';
const FAKE_ACP_SCRIPT = path.join(REPO_ROOT, 'fixtures/fake-agents/fake_acp_agent.mjs');
const CSV_OUT = path.join(REPO_ROOT, 'docs/benchmarks/perf02-active-multihost.csv');
const SUMMARY_OUT = path.join(REPO_ROOT, 'docs/benchmarks/perf02-summary.json');
const RUNS = 5;
const SSH_USER = 'nostd';

const READONLY_METRICS_CMD =
  "printf '__NOSTD_STAT1__\\n'; head -n 1 /proc/stat; sleep 0.25; " +
  "printf '__NOSTD_STAT2__\\n'; head -n 1 /proc/stat; " +
  "printf '__NOSTD_MEMINFO__\\n'; cat /proc/meminfo; " +
  "printf '__NOSTD_UPTIME__\\n'; cat /proc/uptime; " +
  "printf '__NOSTD_DF__\\n'; df -P -T -k 2>/dev/null || df -P -k";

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
    if (proc) result.push(proc);
    for (const child of byParent.get(pid) ?? []) {
      queue.push(child.pid);
    }
  }
  return result;
}

function webKitPidSet(processes) {
  return new Set(
    processes.filter((p) => p.args.includes('com.apple.WebKit.')).map((p) => p.pid),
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

function statsSummary(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const p95Idx = Math.min(sorted.length - 1, Math.max(0, Math.ceil(0.95 * sorted.length) - 1));
  return {
    count: sorted.length,
    min: Number(sorted[0].toFixed(2)),
    median: median(sorted),
    p95: Number(sorted[p95Idx].toFixed(2)),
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

function getSelfAncestorPids(processes) {
  const byPid = new Map(processes.map((p) => [p.pid, p]));
  const ancestors = new Set();
  let cur = process.pid;
  while (cur && cur > 1 && !ancestors.has(cur)) {
    ancestors.add(cur);
    cur = byPid.get(cur)?.ppid ?? 0;
  }
  return ancestors;
}

async function terminateTree(rootPid, marker, protectedPids = new Set()) {
  const initialProcs = getProcesses();
  const ancestors = getSelfAncestorPids(initialProcs);
  const isProtected = (pid) => protectedPids.has(pid) || ancestors.has(pid);

  const tree = collectTree(initialProcs, rootPid).filter((p) => !isProtected(p.pid));
  const trackedPids = new Set(tree.map((p) => p.pid));
  trackedPids.add(rootPid);

  for (const p of tree.reverse()) {
    try {
      process.kill(p.pid, 'SIGTERM');
    } catch {
      // already exited
    }
  }

  const matchesTarget = (p) =>
    !isProtected(p.pid) &&
    (trackedPids.has(p.pid) || (Boolean(marker) && p.args.includes(marker)));

  const deadline = Date.now() + 3000;
  while (Date.now() < deadline) {
    const procs = getProcesses();
    if (!procs.some(matchesTarget)) break;
    await sleep(100);
  }

  const survivors = getProcesses().filter(matchesTarget);
  for (const p of survivors) {
    try {
      process.kill(p.pid, 'SIGKILL');
    } catch {
      // ignore
    }
  }

  await sleep(1200);
  const finalLeftovers = getProcesses().filter(matchesTarget);
  return finalLeftovers.length;
}

function inspectNostdPersistedStateReadOnly() {
  const dbPath = path.join(os.homedir(), 'Library/Application Support/io.github.rockyru.nostd/nostd.db');
  if (!fs.existsSync(dbPath)) {
    return { dbExists: false, persistedLastWorkspace: false, matchesRepoRoot: false };
  }
  try {
    const out = execFileSync(
      'python3',
      [
        '-c',
        [
          'import json, sqlite3, sys',
          'p, repo = sys.argv[1], sys.argv[2]',
          'con = sqlite3.connect(f"file:{p}?mode=ro", uri=True)',
          'row = con.execute("SELECT value_json FROM app_settings WHERE key=\'workbench\'").fetchone()',
          'cfg = json.loads(row[0]) if row else {}',
          'last_ws = cfg.get("lastWorkspacePath") or cfg.get("last_workspace_path")',
          'print(json.dumps({"dbExists": True, "persistedLastWorkspace": bool(last_ws), "matchesRepoRoot": last_ws == repo}))',
        ].join('\n'),
        dbPath,
        REPO_ROOT,
      ],
      { encoding: 'utf8', timeout: 5000 },
    );
    return JSON.parse(out.trim());
  } catch (err) {
    return {
      dbExists: true,
      persistedLastWorkspace: null,
      matchesRepoRoot: null,
      readError: err instanceof Error ? err.message : String(err),
    };
  }
}

async function measureNostdRun(runIdx, repoCommit, nostdVersion, launchState) {
  const baselineProcs = getProcesses();
  const protectedPids = new Set(baselineProcs.map((p) => p.pid));
  const baselineWebKit = webKitPidSet(baselineProcs);
  const startMs = performance.now();
  const child = spawn(NOSTD_BIN, [], { stdio: 'ignore', detached: false });
  const rootPid = child.pid;
  let startupMs = 0;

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

  const leftovers = await terminateTree(rootPid, null, protectedPids);

  const launchMode =
    launchState.persistedLastWorkspace === true
      ? launchState.matchesRepoRoot
        ? 'persisted-repo-workspace'
        : 'persisted-other-workspace'
      : launchState.persistedLastWorkspace === false
        ? 'welcome-screen-no-db-workspace'
        : 'unknown-db-state';

  return {
    row: {
      editor: 'nostd',
      version: nostdVersion,
      repo_commit: repoCommit,
      scenario: 'active-workspace',
      run: runIdx,
      editor_rss_mb: toMb(editorKb),
      agent_rss_mb: 0,
      lsp_rss_mb: 0,
      browser_rss_mb: toMb(webKitKb),
      total_tree_rss_mb: toMb(totalKb),
      startup_ms: startupMs,
      cpu_pct: Number(totalCpu),
      notes: `tree_procs=${treeProcs.length};new_webkit_xpc_procs=${newWebKitProcs.length};launch_state=${launchMode};orphan_after_quit=${leftovers}`,
    },
    footprintSample,
  };
}

async function measureVsCodeRun(runIdx, repoCommit, vscodeVersion) {
  const tempRoot = fs.mkdtempSync(path.join(os.tmpdir(), 'nostd-perf02-vscode-'));
  const userDataDir = path.join(tempRoot, 'user-data');
  const extDir = path.join(tempRoot, 'extensions');
  fs.mkdirSync(userDataDir, { recursive: true });
  fs.mkdirSync(extDir, { recursive: true });

  const protectedPids = new Set(getProcesses().map((p) => p.pid));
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
      REPO_ROOT,
    ],
    { stdio: 'ignore', detached: false },
  );

  const rootPid = child.pid;
  let startupMs = 0;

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

  const leftovers = await terminateTree(rootPid, userDataDir, protectedPids);
  fs.rmSync(tempRoot, { recursive: true, force: true });

  return {
    editor: 'vscode-clean',
    version: vscodeVersion,
    repo_commit: repoCommit,
    scenario: 'active-workspace-clean-profile',
    run: runIdx,
    editor_rss_mb: toMb(totalKb),
    agent_rss_mb: 0,
    lsp_rss_mb: 0,
    browser_rss_mb: 0,
    total_tree_rss_mb: toMb(totalKb),
    startup_ms: startupMs,
    cpu_pct: Number(totalCpu),
    notes: `target=repo-root;all_procs=${allProcs.length};isolated_clean_profile=true;orphan_after_quit=${leftovers}`,
  };
}

function runWithStdin(cmd, args, stdinText, timeoutMs) {
  return new Promise((resolve, reject) => {
    const child = spawn(cmd, args, { stdio: ['pipe', 'pipe', 'pipe'] });
    let stdout = '';
    let stderr = '';
    let finished = false;
    const timer = setTimeout(() => {
      if (finished) return;
      finished = true;
      child.kill('SIGKILL');
      reject(new Error(`${cmd} timed out after ${timeoutMs}ms: ${stderr}`));
    }, timeoutMs);

    child.stdout.on('data', (d) => {
      stdout += d.toString();
    });
    child.stderr.on('data', (d) => {
      stderr += d.toString();
    });
    child.on('error', (err) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      reject(err);
    });
    child.on('close', (code) => {
      if (finished) return;
      finished = true;
      clearTimeout(timer);
      if (code !== 0) {
        reject(new Error(`${cmd} exited with ${code}: ${stderr}`));
      } else {
        resolve(stdout);
      }
    });

    child.stdin.write(stdinText);
    child.stdin.end();
  });
}

async function runMultiHostDockerScenario(repoCommit, nostdVersion) {
  const ts = Date.now();
  const containerNames = [1, 2, 3].map((i) => `nostd-perf02-h${i}-${ts}`);
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nostd-perf02-ssh-'));
  const keyPath = path.join(tmpDir, 'id_ed25519');
  const pubKeyPath = `${keyPath}.pub`;
  const knownHostsPath = path.join(tmpDir, 'known_hosts');
  fs.writeFileSync(knownHostsPath, '', { mode: 0o600 });

  execFileSync('/usr/bin/ssh-keygen', [
    '-t',
    'ed25519',
    '-N',
    '',
    '-C',
    'nostd-perf02',
    '-f',
    keyPath,
  ]);
  const pubKey = fs.readFileSync(pubKeyPath, 'utf8').trim();

  const roundResults = [];
  const csvRows = [];
  let hostEntries = [];
  let dockerStatsSample = [];

  try {
    await Promise.all(
      containerNames.map((name) =>
        execFileAsync(
          'docker',
          [
            'run',
            '-d',
            '--name',
            name,
            '-p',
            '127.0.0.1:0:22',
            'alpine:3.21',
            'sh',
            '-c',
            'apk add --no-cache openssh-server openssh-sftp-server >/dev/null && ' +
              `adduser -D ${SSH_USER} && passwd -u ${SSH_USER} >/dev/null 2>&1 || true && ` +
              `mkdir -p /home/${SSH_USER}/.ssh && chmod 700 /home/${SSH_USER}/.ssh && ` +
              `printf '%s\\n' '${pubKey}' > /home/${SSH_USER}/.ssh/authorized_keys && ` +
              `chmod 600 /home/${SSH_USER}/.ssh/authorized_keys && ` +
              `chown -R ${SSH_USER}:${SSH_USER} /home/${SSH_USER}/.ssh && ` +
              'ssh-keygen -A >/dev/null && exec /usr/sbin/sshd -D -e',
          ],
          { encoding: 'utf8', timeout: 120000 },
        ),
      ),
    );

    hostEntries = await Promise.all(
      containerNames.map(async (name) => {
        const { stdout: portOut } = await execFileAsync('docker', ['port', name, '22/tcp'], {
          encoding: 'utf8',
        });
        const port = Number(portOut.trim().split(':').pop());
        let scanLine = '';
        for (let attempt = 0; attempt < 45; attempt += 1) {
          try {
            const { stdout: scanned } = await execFileAsync(
              '/usr/bin/ssh-keyscan',
              ['-T', '5', '-p', String(port), '127.0.0.1'],
              { encoding: 'utf8', timeout: 8000 },
            );
            const found = scanned
              .split('\n')
              .map((l) => l.trim())
              .find((l) => l.includes('ssh-ed25519'));
            if (found) {
              scanLine = found;
              break;
            }
          } catch {
            // wait while openssh-server finishes installing
          }
          await sleep(1000);
        }
        if (!scanLine) {
          throw new Error(`Timed out waiting for ssh-keyscan on ${name} (port ${port})`);
        }
        const fingerprint = execFileSync('/usr/bin/ssh-keygen', ['-lf', '-'], {
          input: `${scanLine}\n`,
          encoding: 'utf8',
        }).trim();
        return { name, port, scanLine, fingerprint };
      }),
    );

    fs.writeFileSync(
      knownHostsPath,
      `${hostEntries.map((h) => h.scanLine).join('\n')}\n`,
      { mode: 0o600 },
    );

    for (let round = 1; round <= RUNS; round += 1) {
      const roundStart = performance.now();
      const hosts = await Promise.all(
        hostEntries.map(async (h) => {
          const sshStart = performance.now();
          const { stdout: metricsOut } = await execFileAsync(
            '/usr/bin/ssh',
            [
              '-F',
              '/dev/null',
              '-o',
              'BatchMode=yes',
              '-o',
              'StrictHostKeyChecking=yes',
              '-o',
              `UserKnownHostsFile=${knownHostsPath}`,
              '-o',
              'ForwardAgent=no',
              '-o',
              'ClearAllForwardings=yes',
              '-o',
              'IdentitiesOnly=yes',
              '-o',
              'ConnectTimeout=8',
              '-i',
              keyPath,
              '-p',
              String(h.port),
              '--',
              `${SSH_USER}@127.0.0.1`,
              READONLY_METRICS_CMD,
            ],
            { encoding: 'utf8', timeout: 20000 },
          );
          const sshMs = Number((performance.now() - sshStart).toFixed(2));
          if (
            !metricsOut.includes('__NOSTD_STAT1__') ||
            !metricsOut.includes('__NOSTD_MEMINFO__') ||
            !metricsOut.includes('__NOSTD_DF__')
          ) {
            throw new Error(`Incomplete metrics payload from ${h.name}`);
          }

          const sftpStart = performance.now();
          const sftpOut = await runWithStdin(
            '/usr/bin/sftp',
            [
              '-b',
              '-',
              '-F',
              '/dev/null',
              '-o',
              'BatchMode=yes',
              '-o',
              'StrictHostKeyChecking=yes',
              '-o',
              `UserKnownHostsFile=${knownHostsPath}`,
              '-o',
              'ForwardAgent=no',
              '-o',
              'ClearAllForwardings=yes',
              '-o',
              'IdentitiesOnly=yes',
              '-o',
              'ConnectTimeout=8',
              '-i',
              keyPath,
              '-P',
              String(h.port),
              '--',
              `${SSH_USER}@127.0.0.1`,
            ],
            `ls -la "/home/${SSH_USER}"\n`,
            20000,
          );
          const sftpMs = Number((performance.now() - sftpStart).toFixed(2));
          if (!sftpOut.includes('.ssh')) {
            throw new Error(`Unexpected sftp ls output on ${h.name}`);
          }
          return {
            host: h.name,
            port: h.port,
            sshMs,
            sftpMs,
            hostTotalMs: Number((sshMs + sftpMs).toFixed(2)),
          };
        }),
      );
      const roundWallMs = Number((performance.now() - roundStart).toFixed(2));
      roundResults.push({ round, roundWallMs, hosts });
      csvRows.push({
        editor: 'ssh-sftp-3host',
        version: nostdVersion,
        repo_commit: repoCommit,
        scenario: 'multihost-3-alpine-round',
        run: round,
        editor_rss_mb: 0,
        agent_rss_mb: 0,
        lsp_rss_mb: 0,
        browser_rss_mb: 0,
        total_tree_rss_mb: 0,
        startup_ms: Math.round(roundWallMs),
        cpu_pct: 0,
        notes: `hosts=3;ssh_ok=${hosts.length}/3;sftp_ok=${hosts.length}/3;ssh_med_ms=${median(
          hosts.map((x) => x.sshMs),
        )};sftp_med_ms=${median(hosts.map((x) => x.sftpMs))}`,
      });
    }

    try {
      const { stdout: statsOut } = await execFileAsync(
        'docker',
        [
          'stats',
          '--no-stream',
          '--format',
          '{{.Name}}\t{{.MemUsage}}\t{{.CPUPerc}}',
          ...containerNames,
        ],
        { encoding: 'utf8', timeout: 10000 },
      );
      dockerStatsSample = statsOut
        .trim()
        .split('\n')
        .filter(Boolean)
        .map((line) => {
          const [name, memUsage, cpuPerc] = line.split('\t');
          return { name, memUsage, cpuPerc };
        });
    } catch {
      dockerStatsSample = [];
    }
  } finally {
    for (const name of containerNames) {
      try {
        execFileSync('docker', ['rm', '-f', name], { stdio: 'ignore', timeout: 15000 });
      } catch {
        // continue removing remaining containers
      }
    }
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  const remainingContainers = execFileSync(
    'docker',
    ['ps', '-a', '--filter', 'name=nostd-perf02-', '--format', '{{.Names}}'],
    { encoding: 'utf8' },
  )
    .trim()
    .split('\n')
    .filter(Boolean);

  const allHosts = roundResults.flatMap((r) => r.hosts);
  return {
    summary: {
      containerCount: containerNames.length,
      rounds: RUNS,
      totalSshPolls: allHosts.length,
      successfulSshPolls: allHosts.length,
      totalSftpOps: allHosts.length,
      successfulSftpOps: allHosts.length,
      perHostSshMs: statsSummary(allHosts.map((h) => h.sshMs)),
      perHostSftpMs: statsSummary(allHosts.map((h) => h.sftpMs)),
      perHostCombinedMs: statsSummary(allHosts.map((h) => h.hostTotalMs)),
      roundWallMs: statsSummary(roundResults.map((r) => r.roundWallMs)),
      hostFingerprints: hostEntries.map((h) => ({ name: h.name, fingerprint: h.fingerprint })),
      dockerStatsSample,
      leftoverContainers: remainingContainers.length,
    },
    csvRows,
  };
}

function initializeFakeAcpAgent(agentIdx) {
  return new Promise((resolve, reject) => {
    const startMs = performance.now();
    const child = spawn(process.execPath, [FAKE_ACP_SCRIPT, '--mode', 'normal'], {
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    let stdoutBuf = '';
    let settled = false;
    const timer = setTimeout(() => {
      if (settled) return;
      settled = true;
      reject(new Error(`Fake ACP agent #${agentIdx} initialize timed out`));
    }, 5000);

    child.on('error', (err) => {
      if (settled) return;
      settled = true;
      clearTimeout(timer);
      reject(err);
    });

    child.stdout.on('data', (chunk) => {
      stdoutBuf += chunk.toString();
      const nl = stdoutBuf.indexOf('\n');
      if (nl === -1) return;
      const line = stdoutBuf.slice(0, nl).trim();
      if (!line) return;
      try {
        const msg = JSON.parse(line);
        if (msg.id === 1 && msg.result?.protocolVersion === 1) {
          if (settled) return;
          settled = true;
          clearTimeout(timer);
          resolve({
            child,
            pid: child.pid,
            handshakeMs: Number((performance.now() - startMs).toFixed(2)),
          });
        }
      } catch (err) {
        if (settled) return;
        settled = true;
        clearTimeout(timer);
        reject(err);
      }
    });

    const req = JSON.stringify({
      jsonrpc: '2.0',
      id: 1,
      method: 'initialize',
      params: {
        protocolVersion: 1,
        clientCapabilities: { fs: { readTextFile: false, writeTextFile: false }, terminal: false },
      },
    });
    child.stdin.write(`${req}\n`);
  });
}

async function runConcurrentFakeAcpScenario(agentCount, repoCommit, nostdVersion) {
  const runs = [];
  const csvRows = [];
  const handshakesAll = [];

  for (let runIdx = 1; runIdx <= RUNS; runIdx += 1) {
    const started = await Promise.all(
      Array.from({ length: agentCount }, (_, i) => initializeFakeAcpAgent(i + 1)),
    );
    await sleep(100);
    const procs = getProcesses();
    const pidSet = new Set(started.map((s) => s.pid));
    const matched = procs.filter((p) => pidSet.has(p.pid));
    const summedKb = matched.reduce((sum, p) => sum + p.rssKb, 0);
    const summedCpu = Number(matched.reduce((sum, p) => sum + p.cpuPct, 0).toFixed(1));
    const maxHandshakeMs = Math.max(...started.map((s) => s.handshakeMs));
    handshakesAll.push(...started.map((s) => s.handshakeMs));

    for (const s of started) {
      try {
        process.kill(s.pid, 'SIGTERM');
      } catch {
        // ignore
      }
    }
    const deadline = Date.now() + 3000;
    while (Date.now() < deadline) {
      const alive = getProcesses().some((p) => pidSet.has(p.pid));
      if (!alive) break;
      await sleep(50);
    }
    for (const s of started) {
      try {
        process.kill(s.pid, 'SIGKILL');
      } catch {
        // ignore
      }
    }
    await sleep(250);
    const orphans = getProcesses().filter((p) => pidSet.has(p.pid)).length;

    const rssMb = toMb(summedKb);
    runs.push({
      run: runIdx,
      agentCount,
      agentRssMb: rssMb,
      handshakesMs: started.map((s) => s.handshakeMs),
      maxHandshakeMs,
      orphans,
    });
    csvRows.push({
      editor: 'fake-acp-agent',
      version: nostdVersion,
      repo_commit: repoCommit,
      scenario: agentCount === 1 ? 'concurrent-1-agent' : 'concurrent-2-agents',
      run: runIdx,
      editor_rss_mb: 0,
      agent_rss_mb: rssMb,
      lsp_rss_mb: 0,
      browser_rss_mb: 0,
      total_tree_rss_mb: rssMb,
      startup_ms: Math.round(maxHandshakeMs),
      cpu_pct: summedCpu,
      notes: `agents=${agentCount};observed_pids=${matched.length};orphan_after_quit=${orphans}`,
    });
  }

  return {
    summary: {
      agentCount,
      runs: RUNS,
      totalAgentRssMb: statsSummary(runs.map((r) => r.agentRssMb)),
      handshakeMs: statsSummary(handshakesAll),
      orphanTotal: runs.reduce((sum, r) => sum + r.orphans, 0),
    },
    csvRows,
  };
}

async function main() {
  if (!fs.existsSync(NOSTD_BIN)) {
    throw new Error(`Missing nostd binary at ${NOSTD_BIN}`);
  }
  if (!fs.existsSync(VSCODE_BIN)) {
    throw new Error(`Missing VS Code binary at ${VSCODE_BIN}`);
  }
  execFileSync('docker', ['info', '--format', '{{.ServerVersion}}'], { stdio: 'ignore' });

  const arch = execFileSync('/usr/bin/uname', ['-m'], { encoding: 'utf8' }).trim();
  const osProductVersion = execFileSync('/usr/bin/sw_vers', ['-productVersion'], {
    encoding: 'utf8',
  }).trim();
  const osBuildVersion = execFileSync('/usr/bin/sw_vers', ['-buildVersion'], {
    encoding: 'utf8',
  }).trim();
  const hwModel = execFileSync('/usr/sbin/sysctl', ['-n', 'hw.model'], { encoding: 'utf8' }).trim();
  const memBytes = Number(
    execFileSync('/usr/sbin/sysctl', ['-n', 'hw.memsize'], { encoding: 'utf8' }).trim(),
  );
  const nostdAppKb = Number(
    execFileSync('/usr/bin/du', ['-sk', NOSTD_APP], { encoding: 'utf8' }).trim().split(/\s+/)[0],
  );
  const nostdAppSizeMib = Number((nostdAppKb / 1024).toFixed(2));

  const repoCommit = execFileSync('/usr/bin/git', ['rev-parse', '--short', 'HEAD'], {
    encoding: 'utf8',
  }).trim();
  const nostdPkg = JSON.parse(fs.readFileSync(path.join(REPO_ROOT, 'package.json'), 'utf8'));
  const vscodePkg = JSON.parse(fs.readFileSync(VSCODE_PKG, 'utf8'));
  const nostdVersion = nostdPkg.version;
  const vscodeVersion = vscodePkg.version;

  const launchState = inspectNostdPersistedStateReadOnly();
  const rows = [];
  let footprintSample = null;

  for (let i = 1; i <= RUNS; i += 1) {
    const res = await measureNostdRun(i, repoCommit, nostdVersion, launchState);
    rows.push(res.row);
    if (res.footprintSample) footprintSample = res.footprintSample;
    await sleep(1000);
  }

  for (let i = 1; i <= RUNS; i += 1) {
    rows.push(await measureVsCodeRun(i, repoCommit, vscodeVersion));
    await sleep(1000);
  }

  const dockerScenario = await runMultiHostDockerScenario(repoCommit, nostdVersion);
  rows.push(...dockerScenario.csvRows);

  const acp1 = await runConcurrentFakeAcpScenario(1, repoCommit, nostdVersion);
  const acp2 = await runConcurrentFakeAcpScenario(2, repoCommit, nostdVersion);
  rows.push(...acp1.csvRows, ...acp2.csvRows);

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
    generatedAt: new Date().toISOString(),
    environment: {
      arch,
      osProductVersion,
      osBuildVersion,
      hwModel,
      memGb: Number((memBytes / (1024 ** 3)).toFixed(2)),
    },
    repoCommit,
    nostdVersion,
    nostdAppSizeMib,
    vscodeVersion,
    launchState,
    scenario1ActiveWorkspace: {
      runs: RUNS,
      nostd: {
        totalTreeRssMb: statsSummary(nostdRows.map((r) => r.total_tree_rss_mb)),
        editorOnlyRssMb: statsSummary(nostdRows.map((r) => r.editor_rss_mb)),
        webKitXpcRssMb: statsSummary(nostdRows.map((r) => r.browser_rss_mb)),
        startupMs: statsSummary(nostdRows.map((r) => r.startup_ms)),
        cpuPct: statsSummary(nostdRows.map((r) => r.cpu_pct)),
      },
      vscodeClean: {
        totalTreeRssMb: statsSummary(vscodeRows.map((r) => r.total_tree_rss_mb)),
        startupMs: statsSummary(vscodeRows.map((r) => r.startup_ms)),
        cpuPct: statsSummary(vscodeRows.map((r) => r.cpu_pct)),
      },
      footprintSample,
    },
    scenario2MultiHostDocker: dockerScenario.summary,
    scenario3FakeAcpAgents: {
      oneAgent: acp1.summary,
      twoAgents: acp2.summary,
    },
  };

  fs.writeFileSync(SUMMARY_OUT, `${JSON.stringify(summary, null, 2)}\n`, 'utf8');
  console.log(JSON.stringify(summary, null, 2));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
