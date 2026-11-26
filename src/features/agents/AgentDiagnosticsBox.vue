<script setup lang="ts">
import { ref } from 'vue';
import type { DiagnosticSourceKind } from '../../ipc/types';
import { useAgentsStore } from '../../stores/agents';
import { useServersStore } from '../../stores/servers';

const agents = useAgentsStore();
const servers = useServersStore();

const labelInput = ref('diagnostic-snippet');
const sourceKind = ref<DiagnosticSourceKind>('custom');
const rawInput = ref('');
const questionInput = ref('');

async function onAttachSnippet(): Promise<void> {
  if (!rawInput.value.trim()) return;
  const att = await agents.attachDiagnosticLog(
    labelInput.value.trim() || 'snippet',
    sourceKind.value,
    rawInput.value,
  );
  if (att) {
    rawInput.value = '';
  }
}

async function onAttachInfraLogs(): Promise<void> {
  if (!servers.infraLogsOutput.trim()) return;
  await agents.attachDiagnosticLog('server-infra-logs', 'infra_logs', servers.infraLogsOutput);
}

async function onSendDiagnostic(): Promise<void> {
  const q = questionInput.value.trim();
  if (!q) return;
  questionInput.value = '';
  await agents.sendDiagnosticPrompt(q);
}

async function onParseFixesFromEvents(): Promise<void> {
  const text = (agents.activeDetail?.events ?? [])
    .map((e) => JSON.stringify(e.payload))
    .join('\n');
  if (!text) return;
  await agents.extractProposedFixes(text);
}
</script>

<template>
  <section class="diag-box">
    <div class="diag-head">
      <strong>User-Directed Diagnostics &amp; Sanitized Attachments</strong>
      <div class="diag-actions">
        <button
          v-if="servers.infraLogsOutput"
          type="button"
          class="mini-btn"
          @click="onAttachInfraLogs"
        >
          + Attach Server Logs
        </button>
        <button type="button" class="mini-btn" @click="onParseFixesFromEvents">
          Extract Proposed Fixes
        </button>
      </div>
    </div>

    <div class="attach-row">
      <input v-model="labelInput" type="text" class="text-input" placeholder="Label" />
      <select v-model="sourceKind" class="text-input">
        <option value="custom">Custom Log</option>
        <option value="infra_logs">Infra Logs</option>
        <option value="git_diff">Git Diff</option>
        <option value="job_logs">CI Job Logs</option>
      </select>
      <textarea
        v-model="rawInput"
        rows="2"
        class="text-input"
        placeholder="Paste log or diff to sanitize (tokens/keys/URLs stripped locally before sending)..."
      />
      <button type="button" class="mini-btn" :disabled="!rawInput.trim()" @click="onAttachSnippet">
        Sanitize &amp; Attach
      </button>
    </div>

    <div v-if="agents.attachments.length > 0" class="att-list">
      <div v-for="att in agents.attachments" :key="att.id" class="att-pill">
        <span>
          <strong>{{ att.label }}</strong> ({{ att.sourceKind }} · {{ att.byteLen }} B ·
          {{ att.redactedCount }} redacted)
        </span>
        <button type="button" class="mini-btn" @click="agents.removeDiagnosticAttachment(att.id)">
          ×
        </button>
      </div>
    </div>

    <form class="diag-prompt-row" @submit.prevent="onSendDiagnostic">
      <input
        v-model="questionInput"
        type="text"
        class="text-input"
        placeholder="Ask diagnostic question (AI proposes human-reviewed diffs/commands only)..."
      />
      <button
        type="submit"
        class="mini-btn"
        :disabled="agents.loading || !questionInput.trim()"
      >
        Send Sanitized Diagnostic
      </button>
    </form>

    <div v-if="agents.lastFixPlan" class="fix-plan">
      <div v-for="patch in agents.lastFixPlan.patches" :key="patch.id" class="fix-card">
        <div class="fix-title">Proposed Diff (Human Review Required): {{ patch.title }}</div>
        <pre class="fix-pre">{{ patch.unifiedDiff }}</pre>
      </div>
      <div v-for="cmd in agents.lastFixPlan.commands" :key="cmd.id" class="fix-card">
        <div class="fix-title">
          Proposed Command
          <span v-if="cmd.privileged" class="priv-badge">PRIVILEGED — MANUAL REVIEW</span>
        </div>
        <pre class="fix-pre">{{ cmd.command }}</pre>
      </div>
    </div>
  </section>
</template>

<style scoped>
.diag-box {
  border-top: 1px solid var(--border-subtle);
  padding: 10px 16px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  background: var(--bg-surface);
}

.diag-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  font-size: 12px;
}

.diag-actions {
  display: flex;
  gap: 6px;
}

.attach-row {
  display: flex;
  gap: 6px;
  align-items: flex-start;
  flex-wrap: wrap;
}

.text-input {
  background: var(--bg-app);
  color: var(--text-primary);
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 4px 8px;
  font-size: 12px;
}

.mini-btn {
  padding: 4px 10px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 11px;
  cursor: pointer;
}

.att-list {
  display: flex;
  gap: 6px;
  flex-wrap: wrap;
}

.att-pill {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 3px 8px;
  border-radius: 4px;
  background: var(--accent-muted);
  font-size: 11px;
}

.diag-prompt-row {
  display: flex;
  gap: 6px;
}

.diag-prompt-row .text-input {
  flex: 1;
}

.fix-plan {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.fix-card {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  padding: 6px 8px;
  background: var(--bg-app);
}

.fix-title {
  font-size: 11px;
  font-weight: 600;
  margin-bottom: 4px;
}

.priv-badge {
  margin-left: 6px;
  padding: 1px 5px;
  border-radius: 3px;
  background: rgba(186, 26, 26, 0.2);
  color: var(--danger);
  font-size: 10px;
}

.fix-pre {
  margin: 0;
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-x: auto;
}
</style>
