import { execFileSync } from 'node:child_process';
import crypto from 'node:crypto';
import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

const REPORT_MD = path.join(process.cwd(), 'docs/compliance/phase2-ssh-sftp-report.md');
const CONTAINER_NAME = `nostd-phase2-ssh-${Date.now()}`;
const USERNAME = 'nostd';

function run(cmd, args, opts = {}) {
  return execFileSync(cmd, args, {
    encoding: 'utf8',
    timeout: opts.timeout ?? 30000,
    ...opts,
  });
}

function buildSftpBaseArgs(port, identityFile, knownHostsFile) {
  return [
    '-b',
    '-',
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
    'IdentitiesOnly=yes',
    '-o',
    'ConnectTimeout=8',
    '-i',
    identityFile,
    '-P',
    String(port),
    '--',
    `${USERNAME}@127.0.0.1`,
  ];
}

function runSftpBatch(port, identityFile, knownHostsFile, batch) {
  return run('/usr/bin/sftp', buildSftpBaseArgs(port, identityFile, knownHostsFile), {
    input: batch,
  });
}

const READONLY_METRICS_CMD =
  "printf '__NOSTD_STAT1__\\n'; head -n 1 /proc/stat; sleep 0.25; " +
  "printf '__NOSTD_STAT2__\\n'; head -n 1 /proc/stat; " +
  "printf '__NOSTD_MEMINFO__\\n'; cat /proc/meminfo; " +
  "printf '__NOSTD_UPTIME__\\n'; cat /proc/uptime; " +
  "printf '__NOSTD_DF__\\n'; df -P -T -k 2>/dev/null || df -P -k";

async function main() {
  const tmpDir = fs.mkdtempSync(path.join(os.tmpdir(), 'nostd-phase2-ssh-'));
  const keyPath = path.join(tmpDir, 'id_ed25519');
  const pubKeyPath = `${keyPath}.pub`;
  const knownHostsPath = path.join(tmpDir, 'known_hosts');
  fs.writeFileSync(knownHostsPath, '', { mode: 0o600 });

  run('/usr/bin/ssh-keygen', ['-t', 'ed25519', '-N', '', '-C', 'nostd-phase2-spike', '-f', keyPath]);
  const pubKey = fs.readFileSync(pubKeyPath, 'utf8').trim();

  const summary = {
    containerName: CONTAINER_NAME,
    image: 'alpine:3.21',
    unknownHostRejected: false,
    fingerprint: null,
    metricsSampled: false,
    sftpMkdirOk: false,
    sftpUploadSpacesOk: false,
    sftpListSpacesOk: false,
    sftpDownloadChecksumMatch: false,
    sftpRenameOk: false,
    changedKeyBlocked: false,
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
        'apk add --no-cache openssh-server openssh-sftp-server >/dev/null && ' +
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

    let scanLine = '';
    for (let i = 0; i < 30; i += 1) {
      try {
        const scanned = run('/usr/bin/ssh-keyscan', ['-T', '5', '-p', String(port), '127.0.0.1'], {
          stdio: ['ignore', 'pipe', 'pipe'],
        }).trim();
        const found = scanned.split('\n').find((l) => l.includes('ssh-ed25519'));
        if (found) {
          scanLine = found;
          break;
        }
      } catch {
        // retry while container installs openssh
      }
      await new Promise((r) => setTimeout(r, 1000));
    }
    if (!scanLine) throw new Error('Timed out waiting for container ssh-keyscan');

    // 1. Unknown host must be rejected before pinning
    try {
      runSftpBatch(port, keyPath, knownHostsPath, `ls -la "/home/${USERNAME}"\n`);
      throw new Error('Expected unknown host rejection');
    } catch (err) {
      const msg = String(err.stderr || err.message || err);
      summary.unknownHostRejected =
        msg.includes('Host key verification failed') || msg.includes('No matching host key');
    }

    // 2. Fingerprint and trust/pin
    summary.fingerprint = run('/usr/bin/ssh-keygen', ['-lf', '-'], {
      input: `${scanLine}\n`,
    }).trim();
    fs.writeFileSync(knownHostsPath, `${scanLine}\n`, { mode: 0o600 });

    // 3. Collect read-only Linux metrics
    const metricsRaw = run('/usr/bin/ssh', [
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
      String(port),
      '--',
      `${USERNAME}@127.0.0.1`,
      READONLY_METRICS_CMD,
    ]);
    summary.metricsSampled =
      metricsRaw.includes('__NOSTD_STAT1__') &&
      metricsRaw.includes('__NOSTD_MEMINFO__') &&
      metricsRaw.includes('__NOSTD_DF__');

    // 4. SFTP mkdir, temp upload + rename with space in filename, ls, download checksum, rename
    const remoteDir = `/home/${USERNAME}/phase2 test`;
    runSftpBatch(port, keyPath, knownHostsPath, `mkdir "${remoteDir}"\n`);
    summary.sftpMkdirOk = true;

    const payloadContent = 'nostd phase 2 sftp verification payload\nline 2\n';
    const expectedSha = crypto.createHash('sha256').update(payloadContent).digest('hex');
    const localSrc = path.join(tmpDir, 'source.txt');
    const localDownloadTmp = path.join(tmpDir, '.nostd-sftp-tmp');
    const localDownload = path.join(tmpDir, 'downloaded.txt');
    fs.writeFileSync(localSrc, payloadContent);

    const remoteTmp = `${remoteDir}/.nostd-upload-tmp`;
    const remoteFile = `${remoteDir}/report file.txt`;
    const remoteRenamed = `${remoteDir}/report renamed.txt`;

    runSftpBatch(
      port,
      keyPath,
      knownHostsPath,
      `put "${localSrc}" "${remoteTmp}"\nrename "${remoteTmp}" "${remoteFile}"\n`,
    );
    summary.sftpUploadSpacesOk = true;

    const lsOut = runSftpBatch(port, keyPath, knownHostsPath, `ls -la "${remoteDir}"\n`);
    summary.sftpListSpacesOk = lsOut.includes('report file.txt');

    runSftpBatch(port, keyPath, knownHostsPath, `get "${remoteFile}" "${localDownloadTmp}"\n`);
    fs.renameSync(localDownloadTmp, localDownload);
    const actualSha = crypto
      .createHash('sha256')
      .update(fs.readFileSync(localDownload))
      .digest('hex');
    summary.sftpDownloadChecksumMatch = actualSha === expectedSha;

    runSftpBatch(port, keyPath, knownHostsPath, `rename "${remoteFile}" "${remoteRenamed}"\n`);
    const lsAfterRename = runSftpBatch(port, keyPath, knownHostsPath, `ls -la "${remoteDir}"\n`);
    summary.sftpRenameOk =
      lsAfterRename.includes('report renamed.txt') && !lsAfterRename.includes('report file.txt');

    // 5. Host key rotation MITM block
    run('docker', [
      'exec',
      CONTAINER_NAME,
      'sh',
      '-c',
      'rm -f /etc/ssh/ssh_host_* && ssh-keygen -A >/dev/null && kill -HUP 1',
    ]);
    await new Promise((r) => setTimeout(r, 800));
    try {
      runSftpBatch(port, keyPath, knownHostsPath, `ls -la "${remoteDir}"\n`);
      throw new Error('Expected host key change rejection');
    } catch (err) {
      const msg = String(err.stderr || err.message || err);
      summary.changedKeyBlocked =
        msg.includes('REMOTE HOST IDENTIFICATION HAS CHANGED') ||
        msg.includes('Host key verification failed');
    }
  } finally {
    try {
      run('docker', ['rm', '-f', CONTAINER_NAME], { stdio: 'ignore' });
    } catch {
      // ignore if already removed
    }
    const leftovers = run('docker', ['ps', '-a', '--filter', `name=${CONTAINER_NAME}`, '--format', '{{.Names}}']).trim();
    summary.cleanupVerified = leftovers === '';
    fs.rmSync(tmpDir, { recursive: true, force: true });
  }

  const report = `# Phase 2 Live SSH & SFTP Disposable Container Verification

- **Container:** \`${summary.containerName}\` (\`${summary.image}\`, removed immediately after test)
- **Cleanup Verified (0 leftover containers):** \`${summary.cleanupVerified}\`
- **Unknown Host Rejected Before Pinning:** \`${summary.unknownHostRejected}\`
- **Pinned Host Fingerprint:** \`${summary.fingerprint}\`
- **Read-Only \`/proc\` Linux Metrics Collected:** \`${summary.metricsSampled}\`
- **SFTP \`mkdir\` (path with spaces):** \`${summary.sftpMkdirOk}\`
- **SFTP Temp Upload + Rename (filename with spaces):** \`${summary.sftpUploadSpacesOk}\`
- **SFTP \`ls -la\` Parsing Verified:** \`${summary.sftpListSpacesOk}\`
- **SFTP Temp Download + SHA-256 Match:** \`${summary.sftpDownloadChecksumMatch}\`
- **SFTP \`rename\` Verified:** \`${summary.sftpRenameOk}\`
- **Rotated Host Key Blocked (MITM Protection):** \`${summary.changedKeyBlocked}\`
`;

  fs.mkdirSync(path.dirname(REPORT_MD), { recursive: true });
  fs.writeFileSync(REPORT_MD, report);
  console.log(JSON.stringify(summary, null, 2));

  const allOk =
    summary.cleanupVerified &&
    summary.unknownHostRejected &&
    summary.metricsSampled &&
    summary.sftpMkdirOk &&
    summary.sftpUploadSpacesOk &&
    summary.sftpListSpacesOk &&
    summary.sftpDownloadChecksumMatch &&
    summary.sftpRenameOk &&
    summary.changedKeyBlocked;

  if (!allOk) {
    process.exit(1);
  }
}

main().catch((err) => {
  console.error(err);
  process.exit(1);
});
