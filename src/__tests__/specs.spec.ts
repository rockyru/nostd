import { describe, expect, it } from 'vitest';
import {
  SPEC_STATE_LABEL,
  applyLineEnding,
  detectLineEnding,
  toEditorText,
  exportFileName,
  isArtifactConflict,
  primarySpecLabel,
  primarySpecTransition,
  requirementRows,
  specSlug,
  specStateTone,
} from '../utils/specs';
import type { SpecState } from '../ipc/types';

describe('spec utils (SC-04)', () => {
  it('labels every state with text', () => {
    for (const s of Object.keys(SPEC_STATE_LABEL) as SpecState[]) {
      expect(SPEC_STATE_LABEL[s].length).toBeGreaterThan(0);
      expect(specStateTone(s)).toBeTypeOf('string');
    }
  });

  it('picks the primary action by state', () => {
    expect(primarySpecTransition('draft', ['clarifying', 'awaiting_approval', 'archived'])).toBe('awaiting_approval');
    expect(primarySpecTransition('clarifying', ['draft', 'awaiting_approval'])).toBe('awaiting_approval');
    expect(primarySpecTransition('awaiting_approval', ['draft', 'clarifying', 'archived'])).toBeNull();
    expect(primarySpecTransition('archived', ['draft'])).toBe('draft');
    expect(primarySpecLabel('archived', 'draft')).toBe('Restore');
    expect(primarySpecLabel('draft', 'awaiting_approval')).toBe('Ask for approval');
  });

  it('mirrors the Rust slug', () => {
    expect(specSlug('Login rate limit!')).toBe('login-rate-limit');
    expect(specSlug('  --Über Café 2.0--  ')).toBe('ber-caf-2-0');
    expect(specSlug('日本語')).toBe('spec');
    expect(specSlug('ab '.repeat(100)).length).toBeLessThanOrEqual(48);
  });

  it('groups criteria under requirements with orphans last', () => {
    const rows = requirementRows({
      requirements: [
        { key: 'REQ-001', text: 'a', line: 1 },
        { key: 'REQ-002', text: 'b', line: 2 },
      ],
      acceptanceCriteria: [
        { key: 'AC-001', requirementKey: 'REQ-002', text: 'x', mandatory: true, line: 3 },
        { key: 'AC-002', requirementKey: 'REQ-009', text: 'y', mandatory: true, line: 4 },
        { key: 'AC-003', requirementKey: null, text: 'z', mandatory: true, line: 5 },
      ],
    });
    expect(rows.map((r) => r.key)).toEqual(['REQ-001', 'REQ-002', 'Unlinked']);
    expect(rows[1].criteria.map((c) => c.key)).toEqual(['AC-001']);
    expect(rows[2].criteria.map((c) => c.key)).toEqual(['AC-002', 'AC-003']);
  });

  it('detects artifact conflicts and names exports', () => {
    expect(isArtifactConflict({ code: 'ARTIFACT_CONFLICT', message: 'x', currentHash: 'h' })).toBe(true);
    expect(isArtifactConflict({ code: 'CONFLICT', message: 'x' })).toBe(false);
    expect(isArtifactConflict(null)).toBe(false);
    expect(exportFileName('SPEC-001-a', 'spec.md')).toBe('SPEC-001-a-spec.md');
  });

  it('round-trips CRLF text through a textarea byte for byte', () => {
    const disk = '# T\r\n\r\n- REQ-001: a\r\n';
    const ending = detectLineEnding(disk);
    expect(ending).toBe('crlf');
    // What the textarea holds (LF) converts back to the original bytes.
    const shown = toEditorText(disk);
    expect(shown).not.toContain('\r');
    expect(new TextEncoder().encode(applyLineEnding(shown, ending))).toEqual(new TextEncoder().encode(disk));
    expect(detectLineEnding('a\nb\n')).toBe('lf');
    expect(detectLineEnding('')).toBe('lf');
    expect(applyLineEnding('a\nb', 'lf')).toBe('a\nb');
  });
});
