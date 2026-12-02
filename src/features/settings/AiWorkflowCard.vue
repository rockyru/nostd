<script setup lang="ts">
import { computed, ref } from 'vue';
import { formatIpcError, projectConfigExport, projectConfigLoad } from '../../ipc/client';
import type { AgentWorkflowConfig, AgentWorkflowProfile } from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  DEFAULT_AGENT_WORKFLOW_CONFIG,
  normalizeAgentWorkflowConfig,
  workflowPreset,
} from '../../utils/agentWorkflow';

const workspace = useWorkspaceStore();
const busy = ref(false);
const notice = ref<string | null>(null);
const error = ref<string | null>(null);

const wf = computed<AgentWorkflowConfig>(() =>
  normalizeAgentWorkflowConfig(workspace.settings.agentWorkflow),
);

async function patchWorkflow(
  patch: Partial<AgentWorkflowConfig>,
  markCustom = true,
): Promise<void> {
  error.value = null;
  notice.value = null;
  const next = normalizeAgentWorkflowConfig({
    ...wf.value,
    ...patch,
    ...(markCustom && patch.profile === undefined ? { profile: 'custom' } : {}),
  });
  await workspace.updateSettings({ agentWorkflow: next });
}

function onEnabledChange(ev: Event): void {
  const checked = (ev.target as HTMLInputElement).checked;
  if (!checked) {
    void workspace.updateSettings({ agentWorkflow: workflowPreset('manual') });
    return;
  }
  if (wf.value.profile === 'manual') {
    void workspace.updateSettings({ agentWorkflow: workflowPreset('balanced') });
    return;
  }
  void patchWorkflow({ enabled: true }, false);
}

function onPresetChange(ev: Event): void {
  const profile = (ev.target as HTMLSelectElement).value as AgentWorkflowProfile;
  if (profile === 'custom') {
    void patchWorkflow({ profile: 'custom', enabled: true }, false);
    return;
  }
  const preset = workflowPreset(profile);
  error.value = null;
  notice.value = null;
  void workspace.updateSettings({ agentWorkflow: preset });
}

function onHintBlur(ev: Event): void {
  const value = (ev.target as HTMLInputElement).value;
  if (value !== wf.value.antigravityModelHint) {
    void patchWorkflow({ antigravityModelHint: value });
  }
}

function onFallbackChange(ev: Event): void {
  const value = (ev.target as HTMLSelectElement).value;
  void patchWorkflow({ claudeFallbackModel: value ? value : null });
}

function onMaxHistoryChange(ev: Event): void {
  const val = Number((ev.target as HTMLInputElement).value);
  if (!Number.isNaN(val)) {
    void patchWorkflow({ httpMaxHistoryMessages: Math.max(0, Math.min(200, Math.round(val))) });
  }
}

function onCompactPctChange(ev: Event): void {
  const val = Number((ev.target as HTMLInputElement).value);
  if (!Number.isNaN(val)) {
    void patchWorkflow({ compactSuggestPct: Math.max(50, Math.min(95, Math.round(val))) });
  }
}

function resetDefaults(): void {
  error.value = null;
  notice.value = 'Reset workflow defaults.';
  void workspace.updateSettings({ agentWorkflow: { ...DEFAULT_AGENT_WORKFLOW_CONFIG } });
}

async function applyProjectYaml(): Promise<void> {
  try {
    error.value = null;
    notice.value = null;
    busy.value = true;
    const summary = await projectConfigLoad();
    if (!summary) {
      notice.value = 'No nostd.yaml found in workspace root.';
      return;
    }
    if (!summary.agentWorkflow) {
      notice.value = 'nostd.yaml has no agent_workflow section.';
      return;
    }
    await workspace.updateSettings({
      agentWorkflow: normalizeAgentWorkflowConfig(summary.agentWorkflow),
    });
    notice.value = 'Applied workflow from nostd.yaml.';
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}

async function copyProjectYaml(): Promise<void> {
  try {
    error.value = null;
    notice.value = null;
    busy.value = true;
    const yaml = await projectConfigExport();
    if (typeof navigator !== 'undefined' && navigator.clipboard?.writeText) {
      await navigator.clipboard.writeText(yaml);
      notice.value = 'Copied nostd.yaml template to clipboard.';
    } else {
      notice.value = 'Generated nostd.yaml (clipboard unavailable in this context).';
    }
  } catch (err) {
    error.value = formatIpcError(err);
  } finally {
    busy.value = false;
  }
}
</script>

<template>
  <section class="section" aria-label="AI Workflow">
    <div class="section-head">
      <div class="section-title">AI workflow</div>
      <div class="head-actions">
        <span class="badge" :class="{ ok: wf.enabled }">
          {{ wf.enabled ? 'Active' : 'Off' }}
        </span>
        <button type="button" class="mini-btn" @click="resetDefaults">Reset</button>
      </div>
    </div>

    <p class="policy-note">
      Same-provider workflow &amp; token optimization (zero cross-provider chaining).
    </p>

    <div v-if="error" class="err-note">{{ error }}</div>
    <div v-if="notice" class="ok-note">{{ notice }}</div>

    <label class="checkbox-row">
      <input
        type="checkbox"
        aria-label="Optimize provider workflows by default"
        :checked="wf.enabled"
        @change="onEnabledChange"
      />
      <span>Optimize provider workflows by default</span>
    </label>

    <label class="field">
      <span>Workflow preset</span>
      <select aria-label="Workflow preset" :value="wf.profile" @change="onPresetChange">
        <option value="performance">Performance</option>
        <option value="balanced">Balanced (Default)</option>
        <option value="economy">Economy</option>
        <option value="precision">Precision</option>
        <option value="manual">Manual (Off)</option>
        <option value="custom">Custom</option>
      </select>
    </label>

    <div class="wf-group" :class="{ muted: !wf.enabled }">
      <div class="wf-subhead">Antigravity (ACP)</div>
      <label class="checkbox-row">
        <input
          type="checkbox"
          :disabled="!wf.enabled"
          :checked="wf.antigravityPreferOrchestrator"
          @change="
            patchWorkflow({
              antigravityPreferOrchestrator: ($event.target as HTMLInputElement).checked,
            })
          "
        />
        <span>Prefer Orchestrator model</span>
      </label>
      <label class="field">
        <span>Model match hint</span>
        <input
          type="text"
          aria-label="Antigravity model match hint"
          :disabled="!wf.enabled || !wf.antigravityPreferOrchestrator"
          :value="wf.antigravityModelHint"
          @change="onHintBlur"
        />
      </label>
    </div>

    <div class="wf-group" :class="{ muted: !wf.enabled }">
      <div class="wf-subhead">Claude Code</div>
      <label class="checkbox-row">
        <input
          type="checkbox"
          :disabled="!wf.enabled"
          :checked="wf.claudeSubagentHints"
          @change="
            patchWorkflow({ claudeSubagentHints: ($event.target as HTMLInputElement).checked })
          "
        />
        <span>Delegate exploration to subagents</span>
      </label>
      <label class="field">
        <span>Same-plan fallback model</span>
        <select
          aria-label="Claude fallback model"
          :disabled="!wf.enabled"
          :value="wf.claudeFallbackModel ?? ''"
          @change="onFallbackChange"
        >
          <option value="">None</option>
          <option value="sonnet">sonnet</option>
          <option value="haiku">haiku</option>
        </select>
      </label>
    </div>

    <div class="wf-group" :class="{ muted: !wf.enabled }">
      <div class="wf-subhead">Claude &amp; Codex</div>
      <label class="checkbox-row">
        <input
          type="checkbox"
          :disabled="!wf.enabled"
          :checked="wf.adaptiveEffort"
          @change="patchWorkflow({ adaptiveEffort: ($event.target as HTMLInputElement).checked })"
        />
        <span>Adaptive reasoning effort (Auto)</span>
      </label>
    </div>

    <div class="wf-group" :class="{ muted: !wf.enabled }">
      <div class="wf-subhead">Ollama &amp; Metered APIs</div>
      <label class="field">
        <span>Max history messages (0 = all)</span>
        <input
          type="number"
          min="0"
          max="200"
          aria-label="Max HTTP history messages"
          :disabled="!wf.enabled"
          :value="wf.httpMaxHistoryMessages"
          @change="onMaxHistoryChange"
        />
      </label>
      <label class="checkbox-row">
        <input
          type="checkbox"
          :disabled="!wf.enabled"
          :checked="wf.httpConciseSystemPrompt"
          @change="
            patchWorkflow({
              httpConciseSystemPrompt: ($event.target as HTMLInputElement).checked,
            })
          "
        />
        <span>Concise engineering system prompt</span>
      </label>
    </div>

    <div class="wf-group" :class="{ muted: !wf.enabled }">
      <div class="wf-subhead">Context Hygiene</div>
      <label class="field">
        <span>Suggest /compact at % ({{ wf.compactSuggestPct }}%)</span>
        <input
          type="number"
          min="50"
          max="95"
          aria-label="Suggest compact threshold percent"
          :disabled="!wf.enabled"
          :value="wf.compactSuggestPct"
          @change="onCompactPctChange"
        />
      </label>
    </div>

    <div v-if="workspace.workspace" class="yaml-row">
      <button type="button" class="mini-btn" :disabled="busy" @click="applyProjectYaml">
        Load nostd.yaml
      </button>
      <button type="button" class="mini-btn" :disabled="busy" @click="copyProjectYaml">
        Copy nostd.yaml
      </button>
    </div>
  </section>
</template>

<style scoped>
.section-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
}

.head-actions {
  display: flex;
  align-items: center;
  gap: 5px;
}

.policy-note {
  margin: 0;
  font-size: 10.5px;
  line-height: 1.35;
  color: var(--text-muted);
}

.wf-group {
  padding: 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  display: flex;
  flex-direction: column;
  gap: 5px;
}

.wf-group.muted {
  opacity: 0.6;
}

.wf-subhead {
  font-size: 10.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.field {
  display: flex;
  flex-direction: column;
  gap: 3px;
  font-size: 10.5px;
  color: var(--text-secondary);
}

.field input,
.field select {
  padding: 3px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 11px;
}

.checkbox-row {
  display: flex;
  align-items: center;
  gap: 6px;
  font-size: 11px;
  color: var(--text-secondary);
}

.yaml-row {
  display: flex;
  gap: 5px;
  flex-wrap: wrap;
}

.mini-btn {
  padding: 2px 7px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-app);
  color: var(--text-primary);
  font-size: 10.5px;
  cursor: pointer;
  white-space: nowrap;
}

.mini-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.badge {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 1px 5px;
  border-radius: 4px;
  background: var(--bg-hover);
  color: var(--text-muted);
}

.badge.ok {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.err-note {
  font-size: 11px;
  color: var(--danger);
}

.ok-note {
  font-size: 11px;
  color: var(--text-muted);
}
</style>
