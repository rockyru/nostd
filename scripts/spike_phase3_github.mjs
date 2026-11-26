#!/usr/bin/env node
import { execFileSync } from 'node:child_process';
import { existsSync, writeFileSync } from 'node:fs';
import { resolve } from 'node:path';

const GH_PATHS = ['/opt/homebrew/bin/gh', '/usr/local/bin/gh', '/usr/bin/gh'];
const ghBin = GH_PATHS.find((p) => existsSync(p));
if (!ghBin) {
  console.error('No allowlisted gh binary found');
  process.exit(1);
}

const SLUG = 'rockyru/nostd';
const MAX_LOG_BYTES = 64 * 1024;

function runGh(args) {
  return execFileSync(ghBin, args, {
    encoding: 'utf8',
    env: { ...process.env, GH_PROMPT_DISABLED: '1', GIT_TERMINAL_PROMPT: '0' },
  });
}

function redact(text) {
  return text
    .replace(/gh[pousr]_[A-Za-z0-9_]{20,}/g, '[REDACTED_GH_TOKEN]')
    .replace(/Bearer\s+[A-Za-z0-9\-._~+/]+=*/gi, 'Bearer [REDACTED]');
}

const authOut = runGh(['auth', 'status', '--hostname', 'github.com']);
const authenticated = authOut.includes('Logged in to github.com');

const repoRaw = runGh(['api', '-i', '--method', 'GET', `/repos/${SLUG}`]);
const [repoHdrs, repoBody] = repoRaw.replace(/\r\n/g, '\n').split('\n\n');
const etagLine = repoHdrs
  .split('\n')
  .find((l) => l.toLowerCase().startsWith('etag:'));
const etag = etagLine ? etagLine.split(':').slice(1).join(':').trim() : null;
const repoJson = JSON.parse(repoBody);

let etag304Ok = false;
if (etag) {
  let condRaw = '';
  try {
    condRaw = runGh([
      'api',
      '-i',
      '--method',
      'GET',
      '-H',
      `If-None-Match: ${etag}`,
      `/repos/${SLUG}`,
    ]);
  } catch (err) {
    condRaw = String(err.stdout ?? '');
  }
  etag304Ok = condRaw.startsWith('HTTP/') && condRaw.includes('304 Not Modified');
}

const pulls = JSON.parse(
  runGh(['api', '--method', 'GET', `/repos/${SLUG}/pulls?state=all&per_page=10&page=1`]),
);
const runsPayload = JSON.parse(
  runGh(['api', '--method', 'GET', `/repos/${SLUG}/actions/runs?per_page=5&page=1`]),
);
const runs = runsPayload.workflow_runs ?? [];

let jobLogChecked = false;
let jobLogBytes = 0;
if (runs.length > 0) {
  const jobsPayload = JSON.parse(
    runGh(['api', '--method', 'GET', `/repos/${SLUG}/actions/runs/${runs[0].id}/jobs?per_page=10`]),
  );
  const jobs = jobsPayload.jobs ?? [];
  if (jobs.length > 0) {
    try {
      const logText = runGh([
        'api',
        '--method',
        'GET',
        `/repos/${SLUG}/actions/jobs/${jobs[0].id}/logs`,
      ]);
      const bounded = redact(logText.slice(0, MAX_LOG_BYTES));
      jobLogChecked = true;
      jobLogBytes = Buffer.byteLength(bounded, 'utf8');
    } catch {
      jobLogChecked = false;
    }
  }
}

const report = `# Phase 3 GitHub Read-Only Spike Report

- **Date:** ${new Date().toISOString()}
- **Target Repo:** \`${SLUG}\` (private: \`${repoJson.private}\`, default branch: \`${repoJson.default_branch}\`)
- **gh Binary:** \`${ghBin}\`
- **Auth Status:** ${authenticated ? 'PASS (authenticated)' : 'FAIL'}
- **ETag 304 Conditional GET:** ${etag304Ok ? 'PASS (304 Not Modified)' : 'SKIP/FAIL'}
- **Pull Requests Listed:** ${pulls.length}
- **Workflow Runs Listed:** ${runs.length}
- **Job Logs Bounded + Redacted:** ${jobLogChecked ? `PASS (${jobLogBytes} bytes)` : 'No completed job logs available'}
`;

const reportPath = resolve('docs/compliance/phase3-github-report.md');
writeFileSync(reportPath, report, 'utf8');
console.log(report);
