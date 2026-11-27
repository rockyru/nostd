<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref } from 'vue';
import type { AgentProviderId, DiagnosticAttachment } from '../../ipc/types';
import { providerShortLabel } from '../agents/providerInstall';

/**
 * Consent step before diagnostic logs leave the app: shows exactly what will
 * be sent (already redacted and excerpted), to which provider, and lets the
 * user edit the question. Nothing is sent until "Send" is clicked.
 */
const props = defineProps<{
  provider: AgentProviderId;
  attachment: DiagnosticAttachment;
  question: string;
  busy?: boolean;
}>();

const emit = defineEmits<{
  (e: 'send', question: string): void;
  (e: 'cancel'): void;
}>();

const draft = ref(props.question);
const providerLabel = computed(() => providerShortLabel(props.provider));
const sizeLabel = computed(() => {
  const kb = props.attachment.byteLen / 1024;
  return kb < 1 ? `${props.attachment.byteLen} B` : `${kb.toFixed(1)} KB`;
});
const canSend = computed(() => draft.value.trim().length > 0 && !props.busy);

function onSend(): void {
  if (canSend.value) emit('send', draft.value.trim());
}

function onKeyDown(ev: KeyboardEvent): void {
  if (ev.key === 'Escape') {
    ev.preventDefault();
    emit('cancel');
  }
}

onMounted(() => window.addEventListener('keydown', onKeyDown));
onBeforeUnmount(() => window.removeEventListener('keydown', onKeyDown));
</script>

<template>
  <div class="dp-backdrop" @click.self="emit('cancel')">
    <div
      class="dp-dialog"
      role="dialog"
      aria-modal="true"
      aria-labelledby="dp-title"
      data-testid="diagnose-preview"
    >
      <h3 id="dp-title" class="dp-title">Send to {{ providerLabel }} for diagnosis?</h3>

      <ul class="dp-facts">
        <li>
          <strong>{{ attachment.label }}</strong> · {{ sizeLabel }}
        </li>
        <li data-testid="diagnose-redacted">
          {{ attachment.redactedCount }}
          {{ attachment.redactedCount === 1 ? 'value' : 'values' }} redacted
        </li>
        <li v-if="attachment.omittedLines > 0" data-testid="diagnose-omitted">
          {{ attachment.omittedLines }} lines omitted (kept errors with context and the end of the
          log)
        </li>
        <li v-else-if="attachment.truncated">Cut to fit the size limit</li>
      </ul>

      <label class="dp-label" for="dp-question">Question</label>
      <textarea id="dp-question" v-model="draft" class="dp-question" rows="3" />

      <div class="dp-label">Exactly what will be sent</div>
      <pre class="dp-content" data-testid="diagnose-content">{{ attachment.sanitizedContent }}</pre>

      <p class="dp-note">
        Redaction is best-effort. Check the text above before sending. The agent is asked to
        propose a diff only; it won't push or rerun workflows.
      </p>

      <div class="dp-actions">
        <button type="button" class="dp-cancel" @click="emit('cancel')">Cancel</button>
        <button
          type="button"
          class="dp-send"
          :disabled="!canSend"
          data-testid="diagnose-send"
          @click="onSend"
        >
          {{ busy ? 'Sending…' : `Send to ${providerLabel}` }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.dp-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 200;
}

.dp-dialog {
  width: min(760px, 92vw);
  max-height: 88vh;
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  padding: 16px 18px;
  box-shadow: 0 18px 42px rgba(0, 0, 0, 0.55);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.dp-title {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
}

.dp-facts {
  margin: 0;
  padding-left: 18px;
  font-size: 12px;
  color: var(--text-secondary);
}

.dp-label {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-secondary);
}

.dp-question {
  width: 100%;
  box-sizing: border-box;
  font: inherit;
  font-size: 12.5px;
  background: var(--bg-surface);
  color: var(--text-primary);
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  padding: 6px 8px;
  resize: vertical;
}

.dp-content {
  flex: 1;
  min-height: 120px;
  overflow: auto;
  margin: 0;
  padding: 8px;
  font-size: 11.5px;
  line-height: 1.45;
  background: var(--bg-surface);
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  white-space: pre-wrap;
  word-break: break-word;
}

.dp-note {
  margin: 0;
  font-size: 11.5px;
  color: var(--text-secondary);
}

.dp-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
}

.dp-cancel,
.dp-send {
  border-radius: 6px;
  padding: 6px 12px;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}

.dp-cancel {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-secondary);
}

.dp-send {
  border: none;
  background: var(--accent-muted);
  color: var(--text-primary);
}

.dp-send:disabled {
  opacity: 0.5;
  cursor: default;
}
</style>
