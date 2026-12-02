import { describe, expect, it } from 'vitest';
import {
  buildTranscript,
  mergeEvents,
  mergePrompts,
  type RemoteEvent,
  type RemotePrompt,
} from '../remote/transcript';
import { pairingCodeFromHash, sortSessions, stateLabel, type RemoteSessionSummary } from '../remote/api';
import { formatCountdown, formatLastSeen } from '../utils/remoteControl';

function ev(sequence: number, update: Record<string, unknown>, method = 'session/update'): RemoteEvent {
  return { sequence, method, payload: { update } };
}

describe('buildTranscript', () => {
  it('interleaves prompts with streamed replies and tool steps', () => {
    const events: RemoteEvent[] = [
      ev(1, { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Hel' } }),
      ev(2, { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'lo' } }),
      ev(3, { sessionUpdate: 'tool_call', toolCallId: 't1', title: 'Run tests', status: 'pending' }),
      ev(4, { sessionUpdate: 'tool_call_update', toolCallId: 't1', status: 'completed' }),
      ev(5, { sessionUpdate: 'agent_thought_chunk', content: { text: 'hmm' } }),
      ev(6, { sessionUpdate: 'usage_update', used: 1 }),
      { sequence: 7, method: 'claude/usage', payload: {} },
    ];
    const prompts: RemotePrompt[] = [
      { id: 1, afterSequence: 0, text: 'hi' },
      { id: 2, afterSequence: 4, text: 'and then?' },
    ];
    const items = buildTranscript(events, prompts, true);
    expect(items.map((i) => [i.kind, i.text || i.title])).toEqual([
      ['user', 'hi'],
      ['assistant', 'Hello'],
      ['tool', 'Run tests'],
      ['user', 'and then?'],
      ['thought', 'hmm'],
    ]);
    expect(items[2].status).toBe('ok');
  });

  it('shows attached files by name only', () => {
    const text = '<attached_file name="a.ts">\nconst a = 1;\n</attached_file>\n\nreview this';
    const [item] = buildTranscript([], [{ id: 1, afterSequence: 0, text }], true);
    expect(item.text).toBe('review this');
    expect(item.files).toEqual(['a.ts']);
  });

  it('keeps a running step running only while the turn is live', () => {
    const events = [ev(1, { sessionUpdate: 'tool_call', toolCallId: 'x', title: 'Build' })];
    expect(buildTranscript(events, [], false)[0].status).toBe('run');
    expect(buildTranscript(events, [], true)[0].status).toBe('ok');
    const failed = [ev(1, { sessionUpdate: 'tool_call', toolCallId: 'x', title: 'B', status: 'failed' })];
    expect(buildTranscript(failed, [], true)[0].status).toBe('fail');
  });

  it('renders stop and context-reset markers as notices', () => {
    const items = buildTranscript(
      [
        { sequence: 1, method: 'nostd/turn-stopped', payload: {} },
        { sequence: 2, method: 'nostd/context-reset', payload: { reason: 'Fresh start' } },
      ],
      [],
      true,
    );
    expect(items.map((i) => [i.kind, i.text])).toEqual([
      ['notice', 'Stopped'],
      ['notice', 'Fresh start'],
    ]);
  });
});

describe('merging polled pages', () => {
  it('appends only newer events and prompts', () => {
    const held: RemoteEvent[] = [{ sequence: 1, method: 'm', payload: null }];
    const merged = mergeEvents(held, [
      { sequence: 1, method: 'm', payload: null },
      { sequence: 2, method: 'm', payload: null },
    ]);
    expect(merged.map((e) => e.sequence)).toEqual([1, 2]);
    expect(mergeEvents(merged, [])).toBe(merged);

    const prompts: RemotePrompt[] = [{ id: 1, afterSequence: 0, text: 'a' }];
    expect(mergePrompts(prompts, [{ id: 1, afterSequence: 0, text: 'a' }])).toBe(prompts);
    expect(mergePrompts(prompts, [{ id: 2, afterSequence: 3, text: 'b' }])).toHaveLength(2);
  });
});

describe('phone api helpers', () => {
  it('reads only a six-digit pairing code from the URL fragment', () => {
    expect(pairingCodeFromHash('#pair=012345')).toBe('012345');
    expect(pairingCodeFromHash('#pair=12345')).toBeNull();
    expect(pairingCodeFromHash('#pair=1234567')).toBeNull();
    expect(pairingCodeFromHash('')).toBeNull();
  });

  it('puts sessions that need the user first', () => {
    const base: RemoteSessionSummary = {
      id: '',
      provider: 'codex',
      state: 'ready',
      approvalMode: 'ask',
      agentName: null,
      folder: '',
      lastError: null,
      pendingApprovals: 0,
      lastPrompt: null,
    };
    const sorted = sortSessions([
      { ...base, id: 'idle', folder: 'a' },
      { ...base, id: 'run', state: 'running', folder: 'b' },
      { ...base, id: 'ask', state: 'awaiting-approval', folder: 'c' },
    ]);
    expect(sorted.map((s) => s.id)).toEqual(['ask', 'run', 'idle']);
    expect(stateLabel('awaiting-approval')).toBe('Needs approval');
    expect(stateLabel('ready')).toBe('Ready');
  });
});

describe('settings formatting', () => {
  it('formats the pairing countdown', () => {
    expect(formatCountdown(120_000)).toBe('2:00');
    expect(formatCountdown(64_200)).toBe('1:05');
    expect(formatCountdown(-5)).toBe('0:00');
  });

  it('formats last seen', () => {
    const now = 10 * 86_400_000;
    expect(formatLastSeen(null, now)).toBe('never');
    expect(formatLastSeen(now - 5_000, now)).toBe('just now');
    expect(formatLastSeen(now - 5 * 60_000, now)).toBe('5 min ago');
    expect(formatLastSeen(now - 3 * 3_600_000, now)).toBe('3 h ago');
    expect(formatLastSeen(now - 86_400_000, now)).toBe('1 day ago');
    expect(formatLastSeen(now - 3 * 86_400_000, now)).toBe('3 days ago');
  });
});
