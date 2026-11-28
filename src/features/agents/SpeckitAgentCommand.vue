<script setup lang="ts">
/**
 * SC-13: "Use in agent session…". Spec Kit commands are agent-side slash
 * commands: this only INSERTS `/speckit.<cmd> <args>` into the chosen
 * session's composer draft. The user reviews it and presses Send.
 */
import { computed, ref } from 'vue';
import { useAgentsStore } from '../../stores/agents';
import { queueComposerDraft } from '../../utils/composerHandoff';
import { SPECKIT_COMMANDS, speckitCommandText, type SpeckitCommand, type SpeckitSpelling } from '../../utils/speckit';

const props = defineProps<{ defaultArgs?: string }>();
const emit = defineEmits<{ close: [] }>();

const agents = useAgentsStore();
const sessions = computed(() => agents.sessions.filter((s) => s.state !== 'closed' && s.state !== 'failed'));
const sessionId = ref(
  sessions.value.find((s) => s.id === agents.activeSessionId)?.id ?? sessions.value[0]?.id ?? '',
);
const command = ref<SpeckitCommand>('plan');
const args = ref(props.defaultArgs ?? '');
const spelling = ref<SpeckitSpelling>('.');
const text = computed(() => speckitCommandText(command.value, args.value, spelling.value));

function sessionLabel(id: string, provider: string): string {
  return `${agents.getSessionTitle(id) ?? 'Session'} · ${provider}`;
}

function insert(): void {
  if (!sessionId.value) return;
  queueComposerDraft(sessionId.value, text.value);
  agents.openSession(sessionId.value);
  emit('close');
}
</script>

<template>
  <section class="sac" role="group" aria-label="Use in agent session" data-testid="speckit-agent-cmd">
    <div v-if="!sessions.length" class="sac-meta" data-testid="speckit-agent-no-session">
      No open agent session. Start one first, then insert the command.
    </div>
    <template v-else>
      <select v-model="sessionId" class="sac-input" aria-label="Agent session">
        <option v-for="s in sessions" :key="s.id" :value="s.id">{{ sessionLabel(s.id, s.provider) }}</option>
      </select>
      <div class="sac-row">
        <select v-model="command" class="sac-input" aria-label="Spec Kit command" data-testid="speckit-agent-command">
          <option v-for="c in SPECKIT_COMMANDS" :key="c" :value="c">{{ c }}</option>
        </select>
        <input
          v-model="args"
          class="sac-input"
          type="text"
          placeholder="Arguments (optional)"
          aria-label="Command arguments"
          data-testid="speckit-agent-args"
        />
      </div>
      <fieldset class="sac-row sac-spell">
        <legend class="sac-meta">Spelling</legend>
        <label><input v-model="spelling" type="radio" value="." /> /speckit.{{ command }}</label>
        <label><input v-model="spelling" type="radio" value="-" /> /speckit-{{ command }}</label>
      </fieldset>
      <p class="sac-meta">
        Spelling differs by integration: some agents use <code>/speckit-&lt;cmd&gt;</code>. The text is inserted into
        the composer; nothing is sent until you press Send.
      </p>
      <code class="sac-preview" data-testid="speckit-agent-preview">{{ text }}</code>
    </template>
    <div class="sac-row">
      <button
        type="button"
        class="sac-btn primary"
        :disabled="!sessionId"
        data-testid="speckit-agent-insert"
        @click="insert"
      >
        Insert into composer
      </button>
      <button type="button" class="sac-btn" @click="emit('close')">Cancel</button>
    </div>
  </section>
</template>

<style scoped>
.sac {
  display: flex;
  flex-direction: column;
  gap: 6px;
  padding: 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  min-width: 0;
}
.sac-row {
  display: flex;
  align-items: center;
  gap: 6px;
  flex-wrap: wrap;
  min-width: 0;
}
.sac-spell {
  border: none;
  margin: 0;
  padding: 0;
  font-size: 11px;
  color: var(--text-secondary);
}
.sac-meta {
  margin: 0;
  padding: 0;
  font-size: 11px;
  color: var(--text-muted);
  overflow-wrap: anywhere;
}
.sac-input {
  flex: 1 1 120px;
  min-width: 0;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  padding: 4px 6px;
}
.sac-preview {
  font-family: var(--font-mono);
  font-size: 11px;
  overflow-wrap: anywhere;
  color: var(--text-primary);
}
.sac-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 11.5px;
  padding: 4px 8px;
  cursor: pointer;
}
.sac-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}
.sac-btn:disabled {
  opacity: 0.5;
  cursor: default;
}
.sac-btn.primary {
  background: var(--accent);
  border-color: var(--accent);
  color: var(--on-accent);
}

.sac-btn:focus-visible,
.sac-input:focus-visible {
  outline: 1px solid var(--accent);
  outline-offset: 1px;
}
</style>
