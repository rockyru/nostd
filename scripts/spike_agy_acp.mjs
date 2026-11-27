import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import readline from 'node:readline';

const AGY_BIN = process.env.AGY_BIN || path.join(os.homedir(), '.local/bin/agy');
const FIXTURE_DIR = path.join(process.cwd(), 'fixtures/sample-workspace');
const REPORT_PATH = path.join(process.cwd(), 'docs/compliance/agy-acp-smoke.json');

function redactSecrets(text) {
  return text
    .replace(/Bearer\s+[A-Za-z0-9._-]+/gi, 'Bearer [REDACTED]')
    .replace(/sk-[A-Za-z0-9_-]{12,}/g, '[REDACTED_TOKEN]')
    .replace(/ya29\.[A-Za-z0-9_-]{16,}/g, '[REDACTED_OAUTH_TOKEN]')
    .replace(/AIza[0-9A-Za-z_-]{20,}/g, '[REDACTED_API_KEY]')
    .replace(/(token|password|secret|api[_-]?key)\s*[:=]\s*[^\s"']+/gi, '$1=[REDACTED]');
}

async function runSmoke() {
  if (!fs.existsSync(AGY_BIN)) {
    return {
      installed: false,
      error: `${AGY_BIN} not found`,
    };
  }

  const version = execFileSync(AGY_BIN, ['--version'], { encoding: 'utf8' }).trim();
  const child = spawn(AGY_BIN, ['acp', '--stdio'], {
    cwd: FIXTURE_DIR,
    stdio: ['pipe', 'pipe', 'pipe'],
  });

  const stderrLines = [];
  const stdoutLines = [];
  let initializeResponse = null;
  let timedOut = false;

  const outRl = readline.createInterface({ input: child.stdout });
  const errRl = readline.createInterface({ input: child.stderr });

  outRl.on('line', (line) => {
    const clean = redactSecrets(line);
    stdoutLines.push(clean);
    try {
      const msg = JSON.parse(line);
      if (msg.id === 1) {
        initializeResponse = msg;
      }
    } catch {
      // Non-JSON line on stdout, keep redacted
    }
  });

  errRl.on('line', (line) => {
    if (stderrLines.length < 40) {
      stderrLines.push(redactSecrets(line));
    }
  });

  const initReq = {
    jsonrpc: '2.0',
    id: 1,
    method: 'initialize',
    params: {
      protocolVersion: 1,
      clientCapabilities: {
        fs: { readTextFile: false, writeTextFile: false },
        terminal: false,
      },
      clientInfo: {
        name: 'nostd-phase0b-spike',
        version: '0.1.0',
      },
    },
  };

  child.stdin.write(`${JSON.stringify(initReq)}\n`);

  const deadline = Date.now() + 8000;
  while (!initializeResponse && child.exitCode === null && Date.now() < deadline) {
    await new Promise((r) => setTimeout(r, 100));
  }
  if (!initializeResponse && child.exitCode === null) {
    timedOut = true;
  }

  try {
    child.kill('SIGTERM');
  } catch {
    // Ignore
  }
  await new Promise((r) => setTimeout(r, 400));
  if (child.exitCode === null) {
    try {
      child.kill('SIGKILL');
    } catch {
      // Ignore
    }
  }
  await new Promise((r) => setTimeout(r, 200));

  const psOut = execFileSync('/bin/ps', ['-axo', 'pid=,args='], { encoding: 'utf8' });
  const aliveChild = psOut
    .split('\n')
    .some((l) => l.trim().startsWith(`${child.pid} `));

  return {
    installed: true,
    version,
    timedOut,
    exitCode: child.exitCode,
    initializeResponse,
    stdoutLines: stdoutLines.slice(0, 10),
    stderrSample: stderrLines.slice(0, 15),
    orphanAfterKill: aliveChild,
  };
}

runSmoke()
  .then((result) => {
    fs.mkdirSync(path.dirname(REPORT_PATH), { recursive: true });
    fs.writeFileSync(REPORT_PATH, `${JSON.stringify(result, null, 2)}\n`, 'utf8');
    console.log(JSON.stringify(result, null, 2));
  })
  .catch((err) => {
    console.error(err);
    process.exit(1);
  });
