import { describe, expect, it } from 'vitest';
import type { SpeckitDiscovery, SpeckitFeaturePreview, SpeckitImportPreview } from '../ipc/types';
import {
  CONVENTION_NOTE,
  cliLabel,
  countsText,
  expectedHashes,
  importTargets,
  importableFeatures,
  previewStatusLabel,
  specSourceLabel,
  usesConvention,
} from '../utils/speckit';

const file = (relPath: string, sha256: string | null) => ({
  name: relPath.split('/').pop()!,
  relPath,
  sizeBytes: 1,
  sha256,
  status: sha256 ? ('ok' as const) : ('symlink' as const),
});

function feature(relDir: string, verdict: 'supported' | 'partial' | 'unsupported', active = false) {
  return { name: relDir.slice(6), relDir, verdict, files: [], otherFiles: [], active, diagnostics: [] };
}

function pv(relDir: string, over: Partial<SpeckitFeaturePreview> = {}): SpeckitFeaturePreview {
  return {
    relDir,
    title: 'T',
    importable: true,
    status: 'new',
    existingSpecId: null,
    counts: [],
    files: [file(`${relDir}/spec.md`, 'a'.repeat(64)), file(`${relDir}/tasks.md`, null)],
    conflicts: [],
    diagnostics: [],
    ...over,
  };
}

describe('speckit dialog helpers (SC-05)', () => {
  it('lists importable features with the active one first', () => {
    const d = {
      features: [
        feature('specs/001-a', 'supported'),
        feature('specs/002-b', 'partial'),
        feature('specs/003-c', 'supported', true),
      ],
    } as unknown as SpeckitDiscovery;
    expect(importableFeatures(d)).toEqual(['specs/003-c', 'specs/001-a']);
  });

  it('collects expected hashes only for chosen, readable files', () => {
    const p: SpeckitImportPreview = { patterns: [], patternsDigest: '', features: [pv('specs/001-a'), pv('specs/002-b')] };
    expect(expectedHashes(p, ['specs/001-a'])).toEqual({ 'specs/001-a/spec.md': 'a'.repeat(64) });
  });

  it('skips unchanged and non-importable features as import targets', () => {
    const p: SpeckitImportPreview = {
      patterns: [],
      patternsDigest: '',
      features: [pv('specs/001-a'), pv('specs/002-b', { status: 'unchanged' }), pv('specs/003-c', { importable: false })],
    };
    expect(importTargets(p, ['specs/001-a', 'specs/002-b', 'specs/003-c'])).toEqual(['specs/001-a']);
    expect(importTargets(null, ['specs/001-a'])).toEqual([]);
    expect(previewStatusLabel(p.features[1])).toBe('Already imported');
    expect(previewStatusLabel(p.features[2])).toBe('Cannot import');
    expect(previewStatusLabel(pv('x', { status: 'changed' }))).toContain('re-import');
  });

  it('summarises id counts and flags unverified conventions', () => {
    const f = pv('specs/001-a', {
      counts: [
        { prefix: 'REQ-', kind: 'requirement', origin: 'native', count: 0 },
        { prefix: 'FR-', kind: 'requirement', origin: 'convention', count: 2 },
      ],
    });
    expect(countsText(f)).toBe('FR- 2');
    expect(usesConvention(f)).toBe(true);
    expect(countsText(pv('x'))).toBe('No ids found');
    expect(CONVENTION_NOTE).toContain('not stated in official docs');
  });

  it('labels the CLI state and the spec source', () => {
    expect(cliLabel({ status: 'not_installed', output: null })).toContain('not installed');
    expect(cliLabel({ status: 'ok', output: 'specify 0.1' })).toContain('specify 0.1');
    expect(cliLabel({ status: 'failed', output: 'bad flag' })).toContain('bad flag');
    expect(specSourceLabel({ sourceKind: 'speckit' })).toBe('Spec Kit');
    expect(specSourceLabel({ sourceKind: 'native' })).toBeNull();
  });
});
