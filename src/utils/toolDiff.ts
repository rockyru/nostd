/**
 * Extracts file edits from agent tool-call payloads and turns them into
 * line diffs for the chat timeline (Claude Code style "Update(path)" blocks).
 *
 * Supported shapes:
 * - ACP `content: [{ type: 'diff', path, oldText, newText }]`
 * - Claude Code tool input (`rawInput` / `input`): Edit, MultiEdit, Write
 */

export interface ToolDiff {
  path: string;
  oldText: string;
  newText: string;
  /** True when the tool created/overwrote the whole file (no old text). */
  isNewFile: boolean;
}

export interface DiffRow {
  type: 'ctx' | 'add' | 'del' | 'gap';
  /** 0-based index into the old / new snippet lines, -1 when not applicable. */
  oldIdx: number;
  newIdx: number;
  text: string;
}

function asRecord(v: unknown): Record<string, unknown> | null {
  return v && typeof v === 'object' && !Array.isArray(v) ? (v as Record<string, unknown>) : null;
}

function str(v: unknown): string | null {
  return typeof v === 'string' ? v : null;
}

function diffsFromContent(content: unknown): ToolDiff[] {
  if (!Array.isArray(content)) return [];
  const out: ToolDiff[] = [];
  for (const part of content) {
    const p = asRecord(part);
    if (!p || p.type !== 'diff') continue;
    const path = str(p.path);
    const newText = str(p.newText);
    if (!path || newText === null) continue;
    const oldText = str(p.oldText);
    out.push({ path, oldText: oldText ?? '', newText, isNewFile: oldText === null });
  }
  return out;
}

function diffsFromInput(input: unknown): ToolDiff[] {
  const i = asRecord(input);
  if (!i) return [];
  const path = str(i.file_path) ?? str(i.path) ?? str(i.filePath);
  if (!path) return [];
  const oldStr = str(i.old_string) ?? str(i.oldString);
  const newStr = str(i.new_string) ?? str(i.newString);
  if (oldStr !== null && newStr !== null) {
    return [{ path, oldText: oldStr, newText: newStr, isNewFile: false }];
  }
  if (Array.isArray(i.edits)) {
    return i.edits.flatMap((e) => {
      const r = asRecord(e);
      const o = r ? (str(r.old_string) ?? str(r.oldString)) : null;
      const n = r ? (str(r.new_string) ?? str(r.newString)) : null;
      return o !== null && n !== null ? [{ path, oldText: o, newText: n, isNewFile: false }] : [];
    });
  }
  const content = str(i.content);
  if (content !== null) return [{ path, oldText: '', newText: content, isNewFile: true }];
  return [];
}

export function extractToolDiffs(update: unknown): ToolDiff[] {
  const u = asRecord(update);
  if (!u) return [];
  const fromContent = diffsFromContent(u.content);
  if (fromContent.length > 0) return fromContent;
  return diffsFromInput(u.rawInput ?? u.input ?? u.args);
}

function splitLines(text: string): string[] {
  if (text === '') return [];
  const lines = text.split('\n');
  if (lines[lines.length - 1] === '') lines.pop();
  return lines;
}

/** Above this many LCS cells we skip alignment and show a full replace. */
const MAX_LCS_CELLS = 4_000_000;

/** Full line diff (every line), via LCS on lines. */
export function diffLines(oldText: string, newText: string): DiffRow[] {
  const a = splitLines(oldText);
  const b = splitLines(newText);

  // Trim common prefix/suffix to keep the LCS table small.
  let pre = 0;
  while (pre < a.length && pre < b.length && a[pre] === b[pre]) pre += 1;
  let suf = 0;
  while (
    suf < a.length - pre &&
    suf < b.length - pre &&
    a[a.length - 1 - suf] === b[b.length - 1 - suf]
  ) {
    suf += 1;
  }

  const rows: DiffRow[] = [];
  for (let k = 0; k < pre; k += 1) rows.push({ type: 'ctx', oldIdx: k, newIdx: k, text: a[k] });

  const am = a.slice(pre, a.length - suf);
  const bm = b.slice(pre, b.length - suf);
  const n = am.length;
  const m = bm.length;

  if (n * m > MAX_LCS_CELLS) {
    am.forEach((t, k) => rows.push({ type: 'del', oldIdx: pre + k, newIdx: -1, text: t }));
    bm.forEach((t, k) => rows.push({ type: 'add', oldIdx: -1, newIdx: pre + k, text: t }));
  } else {
    // lcs[i][j] = LCS length of am[i..] and bm[j..]
    const lcs: Uint32Array[] = Array.from({ length: n + 1 }, () => new Uint32Array(m + 1));
    for (let i = n - 1; i >= 0; i -= 1) {
      for (let j = m - 1; j >= 0; j -= 1) {
        lcs[i][j] =
          am[i] === bm[j] ? lcs[i + 1][j + 1] + 1 : Math.max(lcs[i + 1][j], lcs[i][j + 1]);
      }
    }
    let i = 0;
    let j = 0;
    while (i < n || j < m) {
      if (i < n && j < m && am[i] === bm[j]) {
        rows.push({ type: 'ctx', oldIdx: pre + i, newIdx: pre + j, text: am[i] });
        i += 1;
        j += 1;
      } else if (i < n && (j >= m || lcs[i + 1][j] >= lcs[i][j + 1])) {
        // Removals before additions on ties, like a unified diff.
        rows.push({ type: 'del', oldIdx: pre + i, newIdx: -1, text: am[i] });
        i += 1;
      } else {
        rows.push({ type: 'add', oldIdx: -1, newIdx: pre + j, text: bm[j] });
        j += 1;
      }
    }
  }

  for (let k = suf; k > 0; k -= 1) {
    rows.push({
      type: 'ctx',
      oldIdx: a.length - k,
      newIdx: b.length - k,
      text: a[a.length - k],
    });
  }
  return rows;
}

/** Collapses unchanged runs longer than `2 * context` into a gap row. */
export function collapseContext(rows: DiffRow[], context = 3): DiffRow[] {
  const changed = rows.map((r) => r.type !== 'ctx');
  if (!changed.some(Boolean)) return rows;
  const keep = rows.map(() => false);
  rows.forEach((_, idx) => {
    if (!changed[idx]) return;
    for (let k = Math.max(0, idx - context); k <= Math.min(rows.length - 1, idx + context); k += 1) {
      keep[k] = true;
    }
  });
  const out: DiffRow[] = [];
  let gap = 0;
  rows.forEach((r, idx) => {
    if (keep[idx]) {
      if (gap > 0) out.push({ type: 'gap', oldIdx: -1, newIdx: -1, text: `${gap} unchanged lines` });
      gap = 0;
      out.push(r);
    } else {
      gap += 1;
    }
  });
  if (gap > 0) out.push({ type: 'gap', oldIdx: -1, newIdx: -1, text: `${gap} unchanged lines` });
  return out;
}

export function diffStats(rows: DiffRow[]): { added: number; removed: number } {
  let added = 0;
  let removed = 0;
  for (const r of rows) {
    if (r.type === 'add') added += 1;
    else if (r.type === 'del') removed += 1;
  }
  return { added, removed };
}

/** 1-based line where `snippet` starts inside `fileContent`, or null. */
export function findSnippetLine(fileContent: string, snippet: string): number | null {
  if (!snippet) return null;
  const at = fileContent.indexOf(snippet);
  if (at === -1) return null;
  let line = 1;
  for (let k = 0; k < at; k += 1) if (fileContent.charCodeAt(k) === 10) line += 1;
  return line;
}

/** Workspace-relative path for display / reading, or null if outside the workspace. */
export function toWorkspaceRelative(path: string, root: string | null | undefined): string | null {
  if (!root) return null;
  const base = root.endsWith('/') ? root : `${root}/`;
  if (path.startsWith(base)) return path.slice(base.length);
  if (!path.startsWith('/') && !/^[A-Za-z]:[\\/]/.test(path)) return path;
  return null;
}
