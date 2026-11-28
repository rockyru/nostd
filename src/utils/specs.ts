import type {
  AppErrorPayload,
  SpecAcceptanceCriterion,
  SpecDetail,
  SpecRequirement,
  SpecState,
  SpecSummary,
} from '../ipc/types';

/** Text label for every spec state (chips never rely on colour alone). */
export const SPEC_STATE_LABEL: Record<SpecState, string> = {
  draft: 'Draft',
  clarifying: 'Clarifying',
  awaiting_approval: 'Awaiting approval',
  approved: 'Approved',
  superseded: 'Superseded',
  archived: 'Archived',
};

export type SpecTone = 'neutral' | 'active' | 'attention' | 'done';

export function specStateTone(state: SpecState): SpecTone {
  switch (state) {
    case 'clarifying':
      return 'active';
    case 'awaiting_approval':
      return 'attention';
    case 'approved':
      return 'done';
    default:
      return 'neutral';
  }
}

/** Button label for moving a spec to `to`. */
export function specTransitionLabel(to: SpecState): string {
  switch (to) {
    case 'clarifying':
      return 'Clarify';
    case 'awaiting_approval':
      return 'Ask for approval';
    case 'draft':
      return 'Back to draft';
    case 'archived':
      return 'Archive';
    default:
      return SPEC_STATE_LABEL[to];
  }
}

/**
 * The primary action for a state, if one of the allowed transitions:
 * draft/clarifying -> awaiting_approval, archived -> restore (draft).
 */
export function primarySpecTransition(state: SpecState, allowed: SpecState[]): SpecState | null {
  const want: SpecState | null =
    state === 'draft' || state === 'clarifying' ? 'awaiting_approval' : state === 'archived' ? 'draft' : null;
  return want && allowed.includes(want) ? want : null;
}

export function primarySpecLabel(state: SpecState, to: SpecState): string {
  return state === 'archived' && to === 'draft' ? 'Restore' : specTransitionLabel(to);
}

/** Mirror of the Rust folder slug (preview only; Rust decides). */
export function specSlug(title: string): string {
  let out = '';
  let dash = false;
  for (const ch of title) {
    const c = ch.toLowerCase();
    if (/^[a-z0-9]$/.test(c)) {
      out += c;
      dash = false;
    } else if (!dash && out) {
      out += '-';
      dash = true;
    }
    if (out.length >= 48) break;
  }
  out = out.slice(0, 48).replace(/-+$/, '');
  return out || 'spec';
}

export interface RequirementRow {
  requirement: SpecRequirement | null;
  key: string;
  criteria: SpecAcceptanceCriterion[];
}

/** REQ -> AC table; criteria linked to unknown or no requirement go last. */
export function requirementRows(detail: Pick<SpecDetail, 'requirements' | 'acceptanceCriteria'>): RequirementRow[] {
  const rows: RequirementRow[] = detail.requirements.map((r) => ({ requirement: r, key: r.key, criteria: [] }));
  const byKey = new Map(rows.map((r) => [r.key, r]));
  const orphans: SpecAcceptanceCriterion[] = [];
  for (const ac of detail.acceptanceCriteria) {
    const row = ac.requirementKey ? byKey.get(ac.requirementKey) : undefined;
    if (row) row.criteria.push(ac);
    else orphans.push(ac);
  }
  if (orphans.length) rows.push({ requirement: null, key: 'Unlinked', criteria: orphans });
  return rows;
}

export type LineEnding = 'lf' | 'crlf';

/** Line ending of loaded text: CRLF when most line breaks are CRLF. */
export function detectLineEnding(text: string): LineEnding {
  const crlf = text.split('\r\n').length - 1;
  const lf = text.split('\n').length - 1 - crlf;
  return crlf > 0 && crlf >= lf ? 'crlf' : 'lf';
}

/** What a textarea shows for `text` (browsers normalise line breaks to LF). */
export function toEditorText(text: string): string {
  return text.replace(/\r\n?/g, '\n');
}

/** Mirror of the Rust conversion applied for the `lineEnding` hint. */
export function applyLineEnding(text: string, ending: LineEnding): string {
  return ending === 'crlf' ? text.replace(/\r\n/g, '\n').replace(/\n/g, '\r\n') : text;
}

export function isArtifactConflict(err: unknown): err is AppErrorPayload {
  return typeof err === 'object' && err !== null && (err as Partial<AppErrorPayload>).code === 'ARTIFACT_CONFLICT';
}

export function shortHash(hash: string): string {
  return hash.slice(0, 10);
}

/** Download file name for an exported artifact: `SPEC-001-slug-spec.md`. */
export function exportFileName(dirName: string, name: string): string {
  return `${dirName}-${name}`;
}

export function specRepoName(s: Pick<SpecSummary, 'homeRepoId'>, repos: Array<{ workspaceId: string; name: string }>): string {
  return repos.find((r) => r.workspaceId === s.homeRepoId)?.name ?? s.homeRepoId;
}
