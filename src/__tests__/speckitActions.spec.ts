import { describe, expect, it } from 'vitest';
import {
  composerHandoffTick,
  insertIntoDraft,
  queueComposerDraft,
  takeComposerDraft,
} from '../utils/composerHandoff';
import {
  SPECKIT_COMMANDS,
  SPECKIT_INSTALL_HINT,
  buildSpeckitAction,
  speckitCommandText,
  validIntegrationKey,
} from '../utils/speckit';

describe('Spec Kit actions (SC-13)', () => {
  it('validates integration keys like the backend', () => {
    expect(validIntegrationKey('claude')).toBe(true);
    expect(validIntegrationKey('a-1')).toBe(true);
    for (const bad of ['', 'Claude', 'a b', '--force', 'x;y', 'a'.repeat(33), '../x']) {
      expect(validIntegrationKey(bad)).toBe(false);
    }
  });

  it('builds actions without force', () => {
    expect(buildSpeckitAction('init_here', ' claude ')).toEqual({ kind: 'init_here', integration: 'claude' });
    expect(buildSpeckitAction('integration_upgrade', 'copilot')).toEqual({
      kind: 'integration_upgrade',
      integration: 'copilot',
    });
    expect(buildSpeckitAction('integration_status', 'ignored')).toEqual({ kind: 'integration_status' });
    expect(buildSpeckitAction('init_here', '--force')).toBeNull();
    expect(JSON.stringify(buildSpeckitAction('init_here', 'claude'))).not.toContain('force');
  });

  it('says nostd never installs the CLI', () => {
    expect(SPECKIT_INSTALL_HINT).toContain('uv tool install specify-cli');
    expect(SPECKIT_INSTALL_HINT).toContain('never installs');
  });
});

describe('Spec Kit agent commands (SC-13)', () => {
  it('lists the documented commands', () => {
    expect([...SPECKIT_COMMANDS]).toEqual([
      'constitution',
      'specify',
      'clarify',
      'plan',
      'checklist',
      'tasks',
      'analyze',
      'implement',
      'converge',
    ]);
  });

  it('renders both spellings, dot by default', () => {
    expect(speckitCommandText('plan', '')).toBe('/speckit.plan');
    expect(speckitCommandText('plan', '  use  Postgres \n')).toBe('/speckit.plan use Postgres');
    expect(speckitCommandText('tasks', 'x', '-')).toBe('/speckit-tasks x');
  });

  it('queues a draft for one session only', () => {
    const before = composerHandoffTick.value;
    queueComposerDraft('s1', '/speckit.plan');
    expect(composerHandoffTick.value).toBe(before + 1);
    expect(takeComposerDraft('s2')).toBeNull();
    expect(takeComposerDraft('s1')).toBe('/speckit.plan');
    expect(takeComposerDraft('s1')).toBeNull();
  });

  it('inserts into an existing draft on a new line', () => {
    expect(insertIntoDraft('', '/speckit.plan')).toBe('/speckit.plan');
    expect(insertIntoDraft('note  \n', '/speckit.plan')).toBe('note\n/speckit.plan');
  });
});
