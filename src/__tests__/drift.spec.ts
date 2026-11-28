import { describe, expect, it } from 'vitest';
import { mount } from '@vue/test-utils';
import type { DriftItem } from '../ipc/types';
import { driftActions, driftReasonLabel, driftSummary } from '../utils/drift';
import { groupFindings, sameOpenFindings } from '../utils/reviewLifecycle';
import DriftBanner from '../features/agents/DriftBanner.vue';

const item = (over: Partial<DriftItem>): DriftItem => ({
  entity: 'spec',
  id: 's1',
  label: 'SPEC-001',
  reason: 'requirements_changed',
  detail: 'SPEC-001: spec.md differs from the approved revision',
  remediation: 're_approve',
  ...over,
});

describe('drift utils (SC-11)', () => {
  it('labels reasons and summarises distinct ones', () => {
    expect(driftReasonLabel('base_changed')).toBe('Base ref moved');
    expect(driftReasonLabel('something_new')).toBe('something new');
    expect(
      driftSummary([
        item({}),
        item({ entity: 'task', id: 't1' }),
        item({ entity: 'review', id: 'r1', reason: 'source_changed', remediation: 're_review' }),
      ]),
    ).toBe('3 stale: requirements changed, source changed');
    expect(driftSummary([])).toBe('');
  });

  it('offers only needed and available actions, in a fixed order', () => {
    const items = [
      item({ remediation: 're_review', entity: 'review' }),
      item({}),
      item({ remediation: 're_run_validation', entity: 'evidence' }),
    ];
    expect(driftActions(items, ['re_approve', 're_run_validation', 're_review'])).toEqual([
      're_approve',
      're_run_validation',
      're_review',
    ]);
    expect(driftActions(items, ['re_approve'])).toEqual(['re_approve']);
    expect(driftActions([item({})], ['re_review'])).toEqual([]);
  });
});

describe('DriftBanner', () => {
  it('lists reasons and emits the chosen remediation', async () => {
    const w = mount(DriftBanner, {
      props: {
        items: [item({}), item({ entity: 'evidence', id: 'e1', reason: 'source_changed', remediation: 're_run_validation' })],
        available: ['re_approve', 're_run_validation'],
      },
    });
    expect(w.text()).toContain('2 stale');
    await w.find('button').trigger('click');
    expect(w.findAll('[data-reason]').map((li) => li.attributes('data-reason'))).toEqual([
      'requirements_changed',
      'source_changed',
    ]);
    await w.find('[data-testid="drift-action-re_run_validation"]').trigger('click');
    expect(w.emitted('action')?.[0]).toEqual(['re_run_validation']);
    expect(w.find('[data-testid="drift-action-re_review"]').exists()).toBe(false);
  });

  it('renders nothing without items', () => {
    const w = mount(DriftBanner, { props: { items: [], available: ['re_approve'] } });
    expect(w.find('[data-testid="drift-banner"]').exists()).toBe(false);
  });
});

describe('finding identity across rounds', () => {
  const f = (id: string, title: string, file: string | null = 'a.ts') => ({
    id,
    severity: 'high' as const,
    category: 'quality' as const,
    title,
    file,
    line: 1,
    detail: '',
    suggestion: null,
  });

  it('detects no progress by identity, never for clean rounds', () => {
    expect(sameOpenFindings([f('1', 'Leak')], [f('2', ' leak ')])).toBe(true);
    expect(sameOpenFindings([f('1', 'Leak')], [f('2', 'Leak'), f('3', 'Race')])).toBe(false);
    expect(sameOpenFindings([f('1', 'Leak')], [f('2', 'Leak', 'b.ts')])).toBe(false);
    expect(sameOpenFindings([], [])).toBe(false);
  });

  it('keeps user-resolved findings apart from open and dismissed ones', () => {
    const g = groupFindings({
      status: 'done',
      report: { verdict: 'changesRequested', summary: '', findings: [f('1', 'A'), f('2', 'B'), f('3', 'C')], categories: [], parseError: null },
      treeId: null,
      approval: null,
      dismissedIds: ['3'],
      resolvedIds: ['1'],
      policy: null,
      round: 1,
    });
    expect(g.open.map((x) => x.id)).toEqual(['2']);
    expect(g.resolved.map((x) => x.id)).toEqual(['1']);
    expect(g.dismissed.map((x) => x.finding.id)).toEqual(['3']);
  });
});
