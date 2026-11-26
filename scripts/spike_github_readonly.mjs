import { execFileSync } from 'node:child_process';
import fs from 'node:fs';
import path from 'node:path';

const REPO = 'rockyru/nostd';
const REPORT_PATH = path.join(process.cwd(), 'docs/compliance/github-spike-result.json');

function ghApiHeaders(endpoint, extraHeaders = []) {
  const args = ['api', '-i', '--method', 'GET'];
  for (const h of extraHeaders) {
    args.push('-H', h);
  }
  args.push(endpoint);
  return execFileSync('gh', args, { encoding: 'utf8' });
}

function parseHeadersAndStatus(raw) {
  const normalized = raw.replace(/\r\n/g, '\n');
  const [head, body = ''] = normalized.split('\n\n');
  const lines = head.split('\n');
  const statusLine = lines[0] ?? '';
  const status = Number(statusLine.split(/\s+/)[1] ?? 0);
  const headers = {};
  for (const l of lines.slice(1)) {
    const idx = l.indexOf(':');
    if (idx !== -1) {
      headers[l.slice(0, idx).trim().toLowerCase()] = l.slice(idx + 1).trim();
    }
  }
  return { status, headers, body };
}

function main() {
  const repoResp = parseHeadersAndStatus(ghApiHeaders(`/repos/${REPO}`));
  const repoJson = JSON.parse(repoResp.body);

  const etag = repoResp.headers.etag ?? null;
  let etagStatus = null;
  if (etag) {
    try {
      const condResp = parseHeadersAndStatus(
        ghApiHeaders(`/repos/${REPO}`, [`If-None-Match: ${etag}`]),
      );
      etagStatus = condResp.status;
    } catch (err) {
      const combined = String(err.stdout || '');
      if (combined.includes('304')) {
        etagStatus = 304;
      }
    }
  }

  const pullsResp = parseHeadersAndStatus(
    ghApiHeaders(`/repos/${REPO}/pulls?state=all&per_page=5`),
  );
  const pullsJson = JSON.parse(pullsResp.body);

  const runsResp = parseHeadersAndStatus(
    ghApiHeaders(`/repos/${REPO}/actions/runs?per_page=5`),
  );
  const runsJson = JSON.parse(runsResp.body);

  let notFoundStatus = null;
  try {
    ghApiHeaders('/repos/rockyru/nostd-nonexistent-phase0b-check');
  } catch (err) {
    const out = String(err.stdout || '');
    const m = out.match(/HTTP\/\S+\s+(\d+)/);
    notFoundStatus = m ? Number(m[1]) : 'error_handled';
  }

  const result = {
    repo: repoJson.full_name,
    visibility: repoJson.visibility ?? (repoJson.private ? 'private' : 'public'),
    repoGetStatus: repoResp.status,
    etagObserved: Boolean(etag),
    conditionalGetStatus: etagStatus,
    rateLimitLimit: Number(repoResp.headers['x-ratelimit-limit'] ?? 0),
    rateLimitRemaining: Number(repoResp.headers['x-ratelimit-remaining'] ?? 0),
    pullsStatus: pullsResp.status,
    pullsCount: Array.isArray(pullsJson) ? pullsJson.length : null,
    workflowRunsStatus: runsResp.status,
    workflowRunsTotalCount: runsJson.total_count ?? null,
    notFoundHandledStatus: notFoundStatus,
  };

  fs.mkdirSync(path.dirname(REPORT_PATH), { recursive: true });
  fs.writeFileSync(REPORT_PATH, `${JSON.stringify(result, null, 2)}\n`, 'utf8');
  console.log(JSON.stringify(result, null, 2));
}

main();
