// Minimal stand-in for `codex app-server --listen stdio://` used by Rust tests.
// Modes: normal (streams a reply after one command approval), signed-out,
// usage-limit (turn fails with codexErrorInfo usageLimitExceeded).
import readline from 'node:readline';

const modeIdx = process.argv.indexOf('--mode');
const mode = modeIdx >= 0 ? process.argv[modeIdx + 1] : 'normal';
const send = (msg) => process.stdout.write(`${JSON.stringify(msg)}\n`);

let nextServerId = 1000;
const waiting = new Map();
let pendingInterrupt = null;
let lastTurnParams = {};

function serverRequest(method, params) {
  const id = nextServerId++;
  send({ id, method, params });
  return new Promise((resolve) => waiting.set(id, resolve));
}

async function runTurn(threadId) {
  const turn = { id: 'turn-1', items: [], status: 'inProgress' };
  send({ method: 'turn/started', params: { threadId, turn } });
  if (mode === 'slow') {
    // Streams one delta, then waits for turn/interrupt.
    send({ method: 'item/agentMessage/delta', params: { threadId, turnId: turn.id, itemId: 'msg-1', delta: 'Working' } });
    pendingInterrupt = () =>
      send({ method: 'turn/completed', params: { threadId, turn: { ...turn, status: 'interrupted' } } });
    return;
  }
  if (mode === 'usage-limit') {
    const error = { message: 'You have hit your usage limit', codexErrorInfo: 'usageLimitExceeded' };
    send({ method: 'error', params: { threadId, turnId: turn.id, willRetry: false, error } });
    send({ method: 'turn/completed', params: { threadId, turn: { ...turn, status: 'failed', error } } });
    return;
  }
  const cmd = { type: 'commandExecution', id: 'cmd-1', command: 'ls', cwd: '.', commandActions: [], status: 'inProgress' };
  send({ method: 'item/started', params: { threadId, turnId: turn.id, item: cmd } });
  const res = await serverRequest('item/commandExecution/requestApproval', {
    threadId,
    turnId: turn.id,
    itemId: 'cmd-1',
    command: 'ls',
    startedAtMs: Date.now(),
  });
  const decision = res?.result?.decision ?? 'missing';
  send({
    method: 'item/completed',
    params: { threadId, turnId: turn.id, item: { ...cmd, status: decision === 'accept' ? 'completed' : 'declined' } },
  });
  const opts = `model=${lastTurnParams.model ?? 'default'} effort=${lastTurnParams.effort ?? 'default'}`;
  for (const delta of ['Hello! ', `decision=${decision} `, opts]) {
    send({ method: 'item/agentMessage/delta', params: { threadId, turnId: turn.id, itemId: 'msg-1', delta } });
  }
  send({
    method: 'item/completed',
    params: { threadId, turnId: turn.id, item: { type: 'agentMessage', id: 'msg-1', text: `Hello! decision=${decision} ${opts}` } },
  });
  send({
    method: 'thread/tokenUsage/updated',
    params: {
      threadId,
      turnId: turn.id,
      tokenUsage: {
        last: { totalTokens: 1200, inputTokens: 1000, cachedInputTokens: 0, outputTokens: 200, reasoningOutputTokens: 0 },
        total: { totalTokens: 1200, inputTokens: 1000, cachedInputTokens: 0, outputTokens: 200, reasoningOutputTokens: 0 },
        modelContextWindow: 272000,
      },
    },
  });
  send({ method: 'turn/completed', params: { threadId, turn: { ...turn, status: 'completed' } } });
}

readline.createInterface({ input: process.stdin }).on('line', (line) => {
  let msg;
  try {
    msg = JSON.parse(line);
  } catch {
    return;
  }
  if (msg.method === undefined && waiting.has(msg.id)) {
    waiting.get(msg.id)(msg);
    waiting.delete(msg.id);
    return;
  }
  switch (msg.method) {
    case 'initialize':
      send({ id: msg.id, result: { userAgent: 'fake-codex/0.0.0', platformFamily: 'unix', platformOs: 'macos' } });
      break;
    case 'initialized':
      break;
    case 'account/read':
      send({
        id: msg.id,
        result:
          mode === 'signed-out'
            ? { account: null, requiresOpenaiAuth: true }
            : { account: { type: 'chatgpt', planType: 'plus' }, requiresOpenaiAuth: true },
      });
      break;
    case 'account/rateLimits/read':
      send({
        id: msg.id,
        result: {
          rateLimits: {
            primary: { usedPercent: 12, windowDurationMins: 300, resetsAt: 1900000000 },
            secondary: { usedPercent: 40, windowDurationMins: 10080, resetsAt: 1900500000 },
          },
        },
      });
      break;
    case 'thread/start':
      send({ id: msg.id, result: { thread: { id: 'thr-1' } } });
      break;
    case 'thread/resume':
      send({ id: msg.id, result: { thread: { id: msg.params.threadId } } });
      break;
    case 'turn/interrupt':
      send({ id: msg.id, result: {} });
      if (pendingInterrupt) {
        pendingInterrupt();
        pendingInterrupt = null;
      }
      break;
    case 'model/list':
      send({
        id: msg.id,
        result: {
          data: [
            {
              id: 'gpt-fast',
              model: 'gpt-fast',
              displayName: 'GPT Fast',
              description: 'Quick',
              hidden: false,
              isDefault: true,
              defaultReasoningEffort: 'medium',
              supportedReasoningEfforts: [
                { reasoningEffort: 'low', description: 'Low' },
                { reasoningEffort: 'medium', description: 'Medium' },
                { reasoningEffort: 'high', description: 'High' },
              ],
            },
            {
              id: 'gpt-deep',
              model: 'gpt-deep',
              displayName: 'GPT Deep',
              description: 'Thorough',
              hidden: false,
              isDefault: false,
              defaultReasoningEffort: 'high',
              supportedReasoningEfforts: [{ reasoningEffort: 'high', description: 'High' }],
            },
          ],
          nextCursor: null,
        },
      });
      break;
    case 'turn/start':
      lastTurnParams = msg.params ?? {};
      send({ id: msg.id, result: { turn: { id: 'turn-1', items: [], status: 'inProgress' } } });
      void runTurn(msg.params.threadId);
      break;
    default:
      if (msg.id !== undefined) send({ id: msg.id, error: { code: -32601, message: 'unknown method' } });
  }
});
