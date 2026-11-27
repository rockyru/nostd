import readline from 'node:readline';

const modeArgIdx = process.argv.indexOf('--mode');
const mode = modeArgIdx !== -1 ? process.argv[modeArgIdx + 1] : 'normal';

function writeRaw(str) {
  process.stdout.write(str);
}

function sendJson(obj) {
  writeRaw(`${JSON.stringify(obj)}\n`);
}

let pendingPromptId = null;

function handleRequest(msg) {
  if (msg.method === 'initialize') {
    const payload = {
      jsonrpc: '2.0',
      id: msg.id,
      result: {
        protocolVersion: 1,
        agentInfo: { name: 'nostd-fake-acp', version: '0.1.0' },
        agentCapabilities: { loadSession: mode === 'load-session' || mode === 'load-session-flood' },
      },
    };

    if (mode === 'fragmented') {
      const encoded = `${JSON.stringify(payload)}\n`;
      const mid = Math.floor(encoded.length / 2);
      writeRaw(encoded.slice(0, mid));
      setTimeout(() => writeRaw(encoded.slice(mid)), 25);
      return;
    }

    if (mode === 'invalid-json') {
      writeRaw('{not-valid-json\n');
      writeRaw('random non-json noise line\n');
      sendJson(payload);
      return;
    }

    if (mode === 'stderr-flood') {
      // 512 KiB flood with synthetic secret-like strings built dynamically to verify redaction
      const authHeader = ['Authoriz', 'ation: ', 'Bear', 'er ', 'sk', '-fake-test-', '998877665544332211'].join('');
      const kvPair = ['api_', 'key', '=', 'supersecretvalue123'].join('');
      const secretLine = `DEBUG upstream ${authHeader} ${kvPair}\n`;
      const padLine = `${'X'.repeat(1000)}\n`;
      for (let i = 0; i < 40; i += 1) {
        process.stderr.write(secretLine);
      }
      for (let i = 0; i < 520; i += 1) {
        process.stderr.write(padLine);
      }
      sendJson(payload);
      return;
    }

    if (mode === 'out-of-order') {
      sendJson({
        jsonrpc: '2.0',
        method: 'session/update',
        params: { sessionId: 'pre-init', kind: 'status', text: 'out-of-order-note' },
      });
      sendJson({ jsonrpc: '2.0', id: 999999, result: { ignored: true } });
      sendJson(payload);
      return;
    }

    sendJson(payload);
    return;
  }

  if (msg.method === 'session/load') {
    // Replay history as notifications before responding, per ACP.
    const count = mode === 'load-session-flood' ? 900 : 1;
    for (let i = 0; i < count; i += 1) {
      sendJson({
        jsonrpc: '2.0',
        method: 'session/update',
        params: {
          sessionId: msg.params?.sessionId,
          update:
            mode === 'load-session-flood'
              ? { sessionUpdate: 'tool_call', toolCallId: `replay-${i}`, title: 'Read' }
              : {
                  sessionUpdate: 'agent_message_chunk',
                  content: { type: 'text', text: 'replayed-history' },
                },
        },
      });
    }
    sendJson({ jsonrpc: '2.0', id: msg.id, result: {} });
    return;
  }

  if (msg.method === 'session/new') {
    sendJson({
      jsonrpc: '2.0',
      id: msg.id,
      result: { sessionId: 'fake-session-1' },
    });
    return;
  }

  if (msg.method === 'session/prompt') {
    if (mode === 'timeout') {
      // Intentionally never reply to test client timeout + process cleanup
      return;
    }

    if (mode === 'streaming-keepalive') {
      let step = 0;
      const timer = setInterval(() => {
        step += 1;
        sendJson({
          jsonrpc: '2.0',
          method: 'session/update',
          params: {
            sessionId: msg.params?.sessionId ?? 'fake-session-1',
            update: {
              sessionUpdate: 'agent_message_chunk',
              content: { type: 'text', text: `chunk-${step} ` },
            },
          },
        });
        if (step >= 5) {
          clearInterval(timer);
          sendJson({
            jsonrpc: '2.0',
            id: msg.id,
            result: { stopReason: 'end_turn' },
          });
        }
      }, 60);
      return;
    }

    if (mode === 'cancellable') {
      // Streams one chunk, then waits for session/cancel.
      pendingPromptId = msg.id;
      sendJson({
        jsonrpc: '2.0',
        method: 'session/update',
        params: {
          sessionId: msg.params?.sessionId ?? 'fake-session-1',
          update: { sessionUpdate: 'agent_message_chunk', content: { type: 'text', text: 'Working' } },
        },
      });
      return;
    }

    if (mode === 'permission-flow') {
      pendingPromptId = msg.id;
      sendJson({
        jsonrpc: '2.0',
        id: 99,
        method: 'session/request_permission',
        params: {
          sessionId: msg.params?.sessionId ?? 'fake-session-1',
          toolCallId: 'tool-1',
          toolName: 'shell.exec',
          title: 'Run shell command',
        },
      });
      return;
    }

    if (mode === 'silent-compact') {
      sendJson({
        jsonrpc: '2.0',
        method: 'session/update',
        params: {
          sessionId: msg.params?.sessionId ?? 'fake-session-1',
          update: {
            sessionUpdate: 'usage_update',
            used: 123200,
            size: 1048576,
          },
        },
      });
      sendJson({
        jsonrpc: '2.0',
        id: msg.id,
        result: {
          stopReason: 'end_turn',
          usage: {
            inputTokens: 120000,
            outputTokens: 3200,
            totalTokens: 123200,
          },
        },
      });
      return;
    }

    sendJson({
      jsonrpc: '2.0',
      method: 'session/update',
      params: { sessionId: 'fake-session-1', kind: 'agent_message_chunk', text: 'Working...' },
    });
    sendJson({
      jsonrpc: '2.0',
      id: msg.id,
      result: { stopReason: 'end_turn', echo: msg.params?.prompt ?? '' },
    });
  }
}

const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
rl.on('line', (line) => {
  const trimmed = line.trim();
  if (!trimmed) return;
  let parsed;
  try {
    parsed = JSON.parse(trimmed);
  } catch {
    return;
  }

  // Handle response to server-to-client permission request
  if (parsed.id === 99 && pendingPromptId !== null && !parsed.method) {
    const promptId = pendingPromptId;
    pendingPromptId = null;
    const outcome = parsed.result?.outcome ?? 'denied';
    sendJson({
      jsonrpc: '2.0',
      id: promptId,
      result: {
        stopReason: outcome === 'approved' ? 'end_turn' : 'permission_denied',
        permissionOutcome: outcome,
      },
    });
    return;
  }

  if (parsed.method === 'session/cancel' && parsed.id === undefined && pendingPromptId !== null) {
    const promptId = pendingPromptId;
    pendingPromptId = null;
    sendJson({ jsonrpc: '2.0', id: promptId, result: { stopReason: 'cancelled' } });
    return;
  }

  if (parsed.method && parsed.id !== undefined) {
    handleRequest(parsed);
  }
});
