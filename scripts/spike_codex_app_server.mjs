// Read-only Codex App Server smoke (AI-03): initialize + account/read only.
// Sends no prompts, starts no login, consumes no quota. Output is redacted.
import { execFileSync, spawn } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';
import readline from 'node:readline';

const CANDIDATES = [
  path.join(process.env.HOME ?? '', '.local/bin/codex'),
  '/opt/homebrew/bin/codex',
  '/usr/local/bin/codex',
];
const CODEX_BIN = CANDIDATES.find((p) => fs.existsSync(p));
const FIXTURE_DIR = path.join(process.cwd(), 'fixtures/sample-workspace');
const REPORT_PATH = path.join(process.cwd(), 'docs/compliance/codex-app-server-smoke.json');

function redact(text) {
  return text
    .replace(/Bearer\s+[A-Za-z0-9._-]+/gi, 'Bearer [REDACTED]')
    .replace(/sk-[A-Za-z0-9_-]{12,}/g, '[REDACTED_TOKEN]')
    .replace(/eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9._-]+/g, '[REDACTED_JWT]')
    .replace(/[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}/g, '[REDACTED_EMAIL]');
}

async function run() {
  if (!CODEX_BIN) return { installed: false };
  const version = execFileSync(CODEX_BIN, ['--version'], { encoding: 'utf8' }).trim();
  const child = spawn(CODEX_BIN, ['app-server', '--listen', 'stdio://'], {
    cwd: FIXTURE_DIR,
    stdio: ['pipe', 'pipe', 'pipe'],
  });
  const responses = new Map();
  const notifications = [];
  readline.createInterface({ input: child.stdout }).on('line', (line) => {
    try {
      const msg = JSON.parse(line);
      if (msg.id !== undefined && !msg.method) responses.set(msg.id, msg);
      else if (msg.method) notifications.push(msg.method);
    } catch {
      /* ignore non-JSON */
    }
  });
  const stderr = [];
  readline.createInterface({ input: child.stderr }).on('line', (l) => {
    if (stderr.length < 20) stderr.push(redact(l));
  });
  const send = (m) => child.stdin.write(`${JSON.stringify(m)}\n`);
  const wait = async (id, ms = 8000) => {
    const end = Date.now() + ms;
    while (!responses.has(id) && child.exitCode === null && Date.now() < end) {
      await new Promise((r) => setTimeout(r, 50));
    }
    return responses.get(id) ?? null;
  };

  send({
    method: 'initialize',
    id: 0,
    params: { clientInfo: { name: 'nostd', title: 'nostd', version: '0.1.0' } },
  });
  const init = await wait(0);
  send({ method: 'initialized', params: {} });
  send({ method: 'account/read', id: 1, params: { refreshToken: false } });
  const account = await wait(1);

  child.kill('SIGTERM');
  await new Promise((r) => setTimeout(r, 500));
  let orphan = false;
  try {
    process.kill(child.pid, 0);
    orphan = true;
  } catch {
    orphan = false;
  }
  const acct = account?.result?.account ?? null;
  return {
    installed: true,
    binary: CODEX_BIN,
    version,
    initializeOk: Boolean(init?.result),
    initializeResultKeys: init?.result ? Object.keys(init.result) : [],
    initializeError: init?.error ? redact(JSON.stringify(init.error)) : null,
    accountReadOk: Boolean(account?.result),
    accountType: acct?.type ?? null,
    planType: acct?.planType ?? null,
    requiresOpenaiAuth: account?.result?.requiresOpenaiAuth ?? null,
    accountError: account?.error ? redact(JSON.stringify(account.error)) : null,
    notifications: [...new Set(notifications)],
    stderr,
    orphanAfterKill: orphan,
  };
}

const report = { date: new Date().toISOString(), ...(await run()) };
fs.writeFileSync(REPORT_PATH, `${JSON.stringify(report, null, 2)}\n`);
console.log(JSON.stringify(report, null, 2));
