import { diffLines, diffStats, toWorkspaceRelative, type ToolDiff } from './toolDiff';

export type ToolCategory = 'read' | 'search' | 'edit' | 'command' | 'other';

export interface ToolStepLike {
  id: string;
  title?: string;
  status?: string;
  raw?: unknown;
}

export interface ToolGroupSummary {
  headline: string;
  preview: string;
  total: number;
  runningCount: number;
  failedCount: number;
  completedCount: number;
  status: 'running' | 'fail' | 'ok' | 'pending';
  counts: Record<ToolCategory, number>;
}

export interface DiffStepLike {
  id: string;
  status?: string;
  raw?: unknown;
  diffs?: ToolDiff[];
}

export interface ChangesOperation {
  key: string;
  stepId: string;
  diff: ToolDiff;
  added: number;
  removed: number;
  status?: string;
  raw?: unknown;
}

export interface ChangesEntry {
  key: string;
  fileName: string;
  dirPath: string;
  displayPath: string;
  openPath: string;
  added: number;
  removed: number;
  editCount: number;
  status?: string;
  operations: ChangesOperation[];
  stepId: string;
  diff: ToolDiff;
  raw?: unknown;
}

export interface ChangesGroupSummary {
  entries: ChangesEntry[];
  fileCount: number;
  totalAdded: number;
  totalRemoved: number;
  status: 'running' | 'fail' | 'ok' | 'pending';
}

const MAX_DIFF_STATS_CACHE = 200;
const diffStatsCache = new Map<string, { added: number; removed: number }>();

const RUNNING_STATUSES = new Set(['in_progress', 'running', 'started', 'executing']);
const PENDING_STATUSES = new Set(['pending', 'queued', 'waiting']);
const FAILED_STATUSES = new Set(['failed', 'error', 'cancelled', 'canceled', 'denied']);
const COMPLETED_STATUSES = new Set(['completed', 'done', 'success', 'ok', 'finished']);

function extractRawRecord(raw: unknown): Record<string, unknown> | null {
  if (!raw || typeof raw !== 'object') return null;
  return raw as Record<string, unknown>;
}

function extractRawInput(raw: unknown): Record<string, unknown> | null {
  const root = extractRawRecord(raw);
  if (!root) return null;
  const upd = extractRawRecord(root.update) ?? root;
  for (const candidate of [upd.rawInput, upd.input, root.rawInput, root.input]) {
    const rec = extractRawRecord(candidate);
    if (rec) return rec;
  }
  return null;
}

function extractRawKindAndName(raw: unknown): { kind: string; name: string } {
  const root = extractRawRecord(raw);
  if (!root) return { kind: '', name: '' };
  const upd = extractRawRecord(root.update) ?? root;
  const kind = typeof upd.kind === 'string' ? upd.kind : typeof root.kind === 'string' ? root.kind : '';
  const nameCandidate =
    (typeof upd.toolName === 'string' && upd.toolName) ||
    (typeof upd.name === 'string' && upd.name) ||
    (typeof root.toolName === 'string' && root.toolName) ||
    (typeof root.name === 'string' && root.name) ||
    '';
  return { kind: kind.toLowerCase(), name: nameCandidate.toLowerCase() };
}

/**
 * Classifies a tool timeline item into a concise category for progressive-disclosure
 * group summaries.
 */
export function classifyToolStep(step: ToolStepLike): ToolCategory {
  const { kind, name } = extractRawKindAndName(step.raw);
  if (kind === 'read') return 'read';
  if (kind === 'search') return 'search';
  if (kind === 'edit' || kind === 'delete' || kind === 'move') return 'edit';
  if (kind === 'execute' || kind === 'command') return 'command';

  const label = `${step.title ?? ''} ${name}`.toLowerCase();
  if (/\b(edit|write|update|patch|replace|create|delete|remove|multi_replace|apply_diff|write_to_file|notebookedit)\b/.test(label)) {
    return 'edit';
  }
  if (/\b(grep|search|glob|find|find_by_name|ripgrep|websearch|webfetch|lookup|grep_search)\b/.test(label)) {
    return 'search';
  }
  if (/\b(bash|sh|zsh|execute|shell|command|run_command|terminal|exec|command_status)\b/.test(label)) {
    return 'command';
  }
  if (/\b(read|view|inspect|cat|head|tail|list|list_dir|ls|stat|read_file|view_file)\b/.test(label)) {
    return 'read';
  }

  const input = extractRawInput(step.raw);
  if (input) {
    if (typeof input.command === 'string' || typeof input.CommandLine === 'string') return 'command';
    if (typeof input.pattern === 'string' || typeof input.query === 'string') return 'search';
    if (
      typeof input.old_string === 'string' ||
      typeof input.new_string === 'string' ||
      typeof input.Replacement === 'string' ||
      typeof input.Target === 'string'
    ) {
      return 'edit';
    }
    if (typeof input.file_path === 'string' || typeof input.path === 'string' || typeof input.Path === 'string') {
      return 'read';
    }
  }

  return 'other';
}

/**
 * Formats an absolute or relative path into a clean display path (workspace-relative
 * when inside `workspaceRoot`, or truncated to at most the trailing 3 segments).
 */
export function shortFilePath(rawPath: string, workspaceRoot?: string | null): string {
  const trimmed = rawPath.trim();
  if (!trimmed) return '';

  const normalized = trimmed.replace(/\\/g, '/');
  const rel = toWorkspaceRelative(normalized, workspaceRoot?.replace(/\\/g, '/') ?? null);
  if (rel !== null) {
    return rel.startsWith('./') ? rel.slice(2) : rel;
  }

  if (normalized.startsWith('./')) {
    return normalized.slice(2);
  }

  const isAbs = normalized.startsWith('/') || /^[A-Za-z]:\//.test(normalized);
  if (!isAbs) return normalized;

  const segments = normalized.split('/').filter(Boolean);
  if (segments.length <= 3) return normalized;
  return `…/${segments.slice(-3).join('/')}`;
}

export function extractStepTarget(step: ToolStepLike, workspaceRoot?: string | null): string {
  const input = extractRawInput(step.raw);
  if (input) {
    for (const key of ['file_path', 'path', 'Path']) {
      const val = input[key];
      if (typeof val === 'string' && val.trim()) {
        return shortFilePath(val, workspaceRoot);
      }
    }
    for (const key of ['command', 'CommandLine', 'pattern', 'query', 'url', 'description']) {
      const val = input[key];
      if (typeof val === 'string' && val.trim()) {
        const oneLine = val.trim().replace(/\s+/g, ' ');
        if (oneLine !== step.title) {
          return oneLine.length > 72 ? `${oneLine.slice(0, 69)}…` : oneLine;
        }
      }
    }
  }
  const title = (step.title ?? '').trim();
  if (title.startsWith('/') || /^[A-Za-z]:[\\/]/.test(title)) {
    return shortFilePath(title, workspaceRoot);
  }
  return title;
}

function summarizeGroupStatus(statuses: Array<string | undefined>): {
  runningCount: number;
  failedCount: number;
  completedCount: number;
  status: 'running' | 'fail' | 'ok' | 'pending';
} {
  let runningCount = 0;
  let pendingCount = 0;
  let failedCount = 0;
  let completedCount = 0;

  for (const rawStatus of statuses) {
    const s = (rawStatus ?? 'pending').toLowerCase();
    if (FAILED_STATUSES.has(s)) {
      failedCount += 1;
    } else if (COMPLETED_STATUSES.has(s)) {
      completedCount += 1;
    } else if (RUNNING_STATUSES.has(s)) {
      runningCount += 1;
    } else if (PENDING_STATUSES.has(s)) {
      pendingCount += 1;
    } else {
      completedCount += 1;
    }
  }

  let status: 'running' | 'fail' | 'ok' | 'pending' = 'ok';
  if (runningCount > 0) status = 'running';
  else if (failedCount > 0) status = 'fail';
  else if (pendingCount > 0 && completedCount === 0) status = 'pending';
  else if (pendingCount > 0) status = 'running';

  return {
    runningCount,
    failedCount,
    completedCount,
    status,
  };
}

/**
 * Summarizes a consecutive group of plain tool steps into a human-friendly headline
 * (`Inspected 4 files · Ran 2 commands`) and a compact target preview.
 */
export function summarizeToolGroup(
  steps: ToolStepLike[],
  workspaceRoot?: string | null,
): ToolGroupSummary {
  const counts: Record<ToolCategory, number> = {
    read: 0,
    search: 0,
    edit: 0,
    command: 0,
    other: 0,
  };

  const previews: string[] = [];
  const seenPreviews = new Set<string>();

  for (const step of steps) {
    const category = classifyToolStep(step);
    counts[category] += 1;
    const target = extractStepTarget(step, workspaceRoot);
    if (target && !seenPreviews.has(target)) {
      seenPreviews.add(target);
      previews.push(target);
    }
  }

  const parts: string[] = [];
  if (counts.read > 0) {
    parts.push(`Inspected ${counts.read} ${counts.read === 1 ? 'file' : 'files'}`);
  }
  if (counts.search > 0) {
    parts.push(`Searched ${counts.search} ${counts.search === 1 ? 'query' : 'queries'}`);
  }
  if (counts.edit > 0) {
    parts.push(`Modified ${counts.edit} ${counts.edit === 1 ? 'file' : 'files'}`);
  }
  if (counts.command > 0) {
    parts.push(`Ran ${counts.command} ${counts.command === 1 ? 'command' : 'commands'}`);
  }
  if (counts.other > 0) {
    parts.push(
      parts.length === 0
        ? `${counts.other} ${counts.other === 1 ? 'action' : 'actions'}`
        : `${counts.other} other`,
    );
  }

  const headline = parts.length > 0 ? parts.join(' · ') : `${steps.length} steps`;
  const preview =
    previews.length <= 3
      ? previews.join(' · ')
      : `${previews.slice(0, 3).join(' · ')} +${previews.length - 3}`;

  const statusMeta = summarizeGroupStatus(steps.map((s) => s.status));

  return {
    headline,
    preview,
    total: steps.length,
    ...statusMeta,
    counts,
  };
}

function getCachedDiffStats(diff: ToolDiff): { added: number; removed: number } {
  const cacheKey = `${diff.oldText}\0${diff.newText}`;
  const cached = diffStatsCache.get(cacheKey);
  if (cached) return cached;

  const stats = diffStats(diffLines(diff.oldText, diff.newText));
  if (diffStatsCache.size >= MAX_DIFF_STATS_CACHE) {
    const oldestKey = diffStatsCache.keys().next().value;
    if (oldestKey !== undefined) {
      diffStatsCache.delete(oldestKey);
    }
  }
  diffStatsCache.set(cacheKey, stats);
  return stats;
}

function splitDisplayPath(displayPath: string): { fileName: string; dirPath: string } {
  const normalized = displayPath.replace(/\\/g, '/');
  const slashIdx = normalized.lastIndexOf('/');
  if (slashIdx === -1) {
    return { fileName: normalized, dirPath: '' };
  }
  return {
    fileName: normalized.slice(slashIdx + 1) || normalized,
    dirPath: normalized.slice(0, slashIdx + 1),
  };
}

/**
 * Summarizes one or more consecutive edit/diff tool steps into unique file rows with
 * consolidated net `+added / -removed` line counts while retaining individual edit
 * operations for expansion.
 */
export function summarizeDiffGroup(
  items: DiffStepLike[],
  workspaceRoot?: string | null,
): ChangesGroupSummary {
  const entriesByPath = new Map<string, ChangesEntry>();
  let totalAdded = 0;
  let totalRemoved = 0;

  for (const item of items) {
    const diffs = item.diffs ?? [];
    for (let idx = 0; idx < diffs.length; idx += 1) {
      const diff = diffs[idx];
      const { added, removed } = getCachedDiffStats(diff);
      const displayPath = shortFilePath(diff.path, workspaceRoot) || diff.path;
      const openPath = toWorkspaceRelative(diff.path, workspaceRoot) ?? displayPath;
      const groupKey = openPath || diff.path;
      totalAdded += added;
      totalRemoved += removed;

      const op: ChangesOperation = {
        key: `${item.id}-${idx}`,
        stepId: item.id,
        diff,
        added,
        removed,
        status: item.status,
        raw: item.raw,
      };

      const existing = entriesByPath.get(groupKey);
      if (existing) {
        existing.operations.push(op);
        existing.editCount = existing.operations.length;
        existing.added += added;
        existing.removed += removed;
        existing.stepId = item.id;
        existing.diff = diff;
        existing.raw = item.raw;
        const agg = summarizeGroupStatus(existing.operations.map((o) => o.status));
        existing.status = agg.status === 'ok' ? 'completed' : agg.status;
      } else {
        const { fileName, dirPath } = splitDisplayPath(displayPath);
        entriesByPath.set(groupKey, {
          key: `file-${groupKey}`,
          fileName,
          dirPath,
          displayPath,
          openPath,
          added,
          removed,
          editCount: 1,
          status: item.status,
          operations: [op],
          stepId: item.id,
          diff,
          raw: item.raw,
        });
      }
    }
  }

  const entries = Array.from(entriesByPath.values());
  const statusMeta = summarizeGroupStatus(items.map((i) => i.status));

  return {
    entries,
    fileCount: entries.length,
    totalAdded,
    totalRemoved,
    status: statusMeta.status,
  };
}
