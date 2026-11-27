import { describe, expect, it } from 'vitest';
import { mount } from '@vue/test-utils';
import DiagnosePreviewDialog from '../features/github/DiagnosePreviewDialog.vue';
import type { DiagnosticAttachment } from '../ipc/types';

const attachment: DiagnosticAttachment = {
  id: 'att-1',
  label: 'Diagnose CI: build',
  sourceKind: 'job_logs',
  sanitizedContent: '... [40 lines omitted]\n##[error]token=[REDACTED] exit code 1',
  byteLen: 2048,
  redactedCount: 2,
  truncated: true,
  omittedLines: 40,
};

function mountDialog(question = 'Why did it fail?') {
  return mount(DiagnosePreviewDialog, {
    props: { provider: 'codex', attachment, question },
  });
}

describe('DiagnosePreviewDialog', () => {
  it('shows exactly the sanitized payload, redaction and omission counts', () => {
    const w = mountDialog();
    expect(w.get('[data-testid="diagnose-content"]').text()).toBe(attachment.sanitizedContent);
    expect(w.get('[data-testid="diagnose-redacted"]').text()).toContain('2 values redacted');
    expect(w.get('[data-testid="diagnose-omitted"]').text()).toContain('40 lines omitted');
    expect(w.emitted('send')).toBeUndefined();
  });

  it('sends only on click, with the edited question', async () => {
    const w = mountDialog();
    await w.get('textarea').setValue('  Is it the lockfile?  ');
    await w.get('[data-testid="diagnose-send"]').trigger('click');
    expect(w.emitted('send')).toEqual([['Is it the lockfile?']]);
  });

  it('blocks sending an empty question and cancels on Escape', async () => {
    const w = mountDialog('');
    expect(w.get('[data-testid="diagnose-send"]').attributes('disabled')).toBeDefined();
    window.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape' }));
    expect(w.emitted('cancel')).toHaveLength(1);
    w.unmount();
  });
});
