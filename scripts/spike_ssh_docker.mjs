import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const REPORT_PATH = path.join(process.cwd(), 'docs/compliance/ssh-spike-result.json');
const CONTAINER_NAME = `nostd-ssh-spike-${Date.now()}`;
const USERNAME = 'nostd';

function run(cmd, args, opts = {}) {
  return execFileSync(cmd, args, {
    encoding: 'utf8',
    timeout: opts.timeout ?? 30000,
    ...opts,
  });
}

function buildHardenedSshArgs(port, identityFile, knownHostsFile, remoteCmd) {
  return [
    '-F',
    '/dev/null',
    '-o',
    'BatchMode=yes',
    '-o',
    'StrictHostKeyChecking=yes',
    '-o',
    `UserKnownHostsFile=${knownHostsFile}`,
    '-o',
    'ForwardAgent=no',
    '-o',
    'ClearAllForwardings=yes',
    '-o',
    'ConnectTimeout=5',
    '-i',
    identityFile,
    '-p',
    String(port),
    '--',
    `${USERNAME}@127.0.0.1`,
    remoteCmd,
  ];
}

const READONLY_METRICS_CMD =
  "printf '__NOSTD_STAT1__\\n'; head -n 1 /proc/stat; sleep 0.25; " +
  "printf '__NOSTD_STAT2__\\n'; head -n 1 /proc/stat; " +
  "printf '__NOSTD_MEMINFO__\\n'; cat /proc/meminfo; " +
  "printf '__NOSTD_UPTIME__\\n'; cat /proc/uptime; " +
  "printf '__NOSTD_DF__\\n'; df -P -T -k 2>/dev/null || df -P -k";

async function main() {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nostd-ssh-spike-'));
  const keyPath = path.join(tmpDir, 'id_ed25519');
  const pubKeyPath = `${keyPath}.pub`;
  const knownHostsPath = path.join(tmpDir, 'known_hosts');
  fs.writeFileSync(knownHostsPath, '', { mode: 0o600 });

  run('/usr/bin/ssh-keygen', ['-t', 'ed25519', '-N', '', '-C', 'nostd-spike', '-f', keyPath]);
  const pubKey = fs.readFileSync(pubKeyPath, 'utf8').trim();

  const result = {
    containerName: CONTAINER_NAME,
    image: 'alpine:3.21',
    unknownHostRejected: false,
    fingerprint: null,
    metricsSampled: false,
    metricsSummary: null,
    changedKeyRejected: false,
    changedKeyError: null,
    cleanupVerified: false,
  };

  try {
    run(
      'docker',
      [
        'run',
        '-d',
        '--name',
        CONTAINER_NAME,
        '-p',
        '127.0.0.1:0:22',
        'alpine:3.21',
        'sh',
        '-c',
        'apk add --no-cache openssh-server >/dev/null && ' +
          `adduser -D ${USERNAME} && passwd -u ${USERNAME} >/dev/null 2>&1 || true && ` +
          `mkdir -p /home/${USERNAME}/.ssh && chmod 700 /home/${USERNAME}/.ssh && ` +
          `printf '%s\\n' '${pubKey}' > /home/${USERNAME}/.ssh/authorized_keys && ` +
          `chmod 600 /home/${USERNAME}/.ssh/authorized_keys && ` +
          `chown -R ${USERNAME}:${USERNAME} /home/${USERNAME}/.ssh && ` +
          'ssh-keygen -A >/dev/null && exec /usr/sbin/sshd -D -e',
      ],
      { timeout: 120000 },
    );

    const portOut = run('docker', ['port', CONTAINER_NAME, '22/tcp']).trim();
    const port = Number(portOut.split(':').pop());

    // Wait for sshd to accept connections via ssh-keyscan
    let scanLine = '';
    for (let i = 0; i < 30; i += 1) {
      try {
        const scanned = run('/usr/bin/ssh-keyscan', ['-p', String(port), '-t', 'ed25519', '127.0.0.1'], {
          stdio: ['ignore', 'pipe', 'pipe'],
        }).trim();
        if (scanned.includes('ssh-ed25519')) {
          scanLine = scanned.split('\n').find((l) => l.includes('ssh-ed25519')) ?? '';
          break;
        }
      } catch {
        // Retry while apk finishes installing openssh-server
      }
      await new Promise((r) => setTimeout(r, 1000));
    }

    if (!scanLine) {
      throw new Error('Timed out waiting for container sshd keyscan');
    }

    // 1. Unknown host must be rejected with StrictHostKeyChecking=yes + empty known_hosts
    try {
      run('/usr/bin/ssh', buildHardenedSshArgs(port, keyPath, knownHostsPath, 'echo SHOULD_FAIL'), {
        stdio: ['ignore', 'pipe', 'pipe'],
      });
    } catch (err) {
      const stderr = String(err.stderr || err.message || '');
      result.unknownHostRejected =
        stderr.includes('Host key verification failed') || stderr.includes('No matching host key');
    }

    // 2. Pin verified fingerprint explicitly and run bounded read-only /proc metrics command
    const fpRaw = execFileSync('/usr/bin/ssh-keygen', ['-lf', '-'], {
      input: `${scanLine}\n`,
      encoding: 'utf8',
    }).trim();
    result.fingerprint = fpRaw;
    fs.writeFileSync(knownHostsPath, `${scanLine}\n`, { mode: 0o600 });

    const metricsRaw = run(
      '/usr/bin/ssh',
      buildHardenedSshArgs(port, keyPath, knownHostsPath, READONLY_METRICS_CMD),
      { stdio: ['ignore', 'pipe', 'pipe'] },
    );

    const hasStat = metricsRaw.includes('__NOSTD_STAT1__') && metricsRaw.includes('__NOSTD_STAT2__');
    const memAvailMatch = metricsRaw.match(/MemAvailable:\s+(\d+)\s+kB/);
    const memFreeMatch = metricsRaw.match(/MemFree:\s+(\d+)\s+kB/);
    const memTotalMatch = metricsRaw.match(/MemTotal:\s+(\d+)\s+kB/);
    result.metricsSampled = Boolean(hasStat && memAvailMatch && memFreeMatch && memTotalMatch);
    result.metricsSummary = {
      memTotalKb: memTotalMatch ? Number(memTotalMatch[1]) : null,
      memAvailableKb: memAvailMatch ? Number(memAvailMatch[1]) : null,
      memFreeKb: memFreeMatch ? Number(memFreeMatch[1]) : null,
      hasDfSection: metricsRaw.includes('__NOSTD_DF__'),
      hasUptimeSection: metricsRaw.includes('__NOSTD_UPTIME__'),
    };

    // 3. Rotate host keys inside container (simulating MITM / host key change) and verify rejection
    run('docker', [
      'exec',
      CONTAINER_NAME,
      'sh',
      '-c',
      'rm -f /etc/ssh/ssh_host_* && ssh-keygen -A >/dev/null && kill -HUP 1',
    ]);
    await new Promise((r) => setTimeout(r, 800));

    try {
      run('/usr/bin/ssh', buildHardenedSshArgs(port, keyPath, knownHostsPath, 'echo SHOULD_FAIL'), {
        stdio: ['ignore', 'pipe', 'pipe'],
      });
    } catch (err) {
      const stderr = String(err.stderr || err.message || '');
      result.changedKeyRejected =
        stderr.includes('REMOTE HOST IDENTIFICATION HAS CHANGED') ||
        stderr.includes('Host key verification failed');
      result.changedKeyError = stderr.split('\n').slice(0, 4).join(' | ');
    }
  } finally {
    try {
      run('docker', ['rm', '-f', CONTAINER_NAME], { stdio: ['ignore', 'pipe', 'pipe'] });
    } catch {
      // Ignore cleanup errors
    }
    try {
      const remaining = run('docker', ['ps', '-a', '--filter', `name=${CONTAINER_NAME}`, '--format', '{{.Names}}']).trim();
      result.cleanupVerified = remaining === '';
    } catch {
      result.cleanupVerified = false;
    }
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  fs.mkdirSync(path.dirname(REPORT_PATH), { recursive: true });
  fs.writeFileSync(REPORT_PATH, `${JSON.stringify(result, null, 2)}\n`, 'utf8');
  console.log(JSON.stringify(result, null, 2));
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
