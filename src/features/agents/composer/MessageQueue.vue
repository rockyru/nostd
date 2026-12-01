<script setup lang="ts">
import type { PromptAttachment } from '../../../ipc/types';
import type { QueuedPrompt } from '../../../stores/agents';
import {
  attachmentSrc,
  isImageAttachment,
  splitAttachedFiles,
  type InlineFile,
} from '../../../utils/attachments';

defineProps<{ queuedPrompts: QueuedPrompt[] }>();

const emit = defineEmits<{
  (e: 'view-attachment', attachment: PromptAttachment): void;
  (e: 'view-text-file', file: InlineFile): void;
  (e: 'remove', id: string): void;
}>();
</script>

<template>
  <ol id="composer-queue" class="queued-list" aria-label="Queued messages">
    <li v-for="(q, idx) in queuedPrompts" :key="q.id" class="queued-item">
      <span class="queued-badge">{{ idx === 0 ? 'Next' : `#${idx + 1}` }}</span>
      <div class="queued-body">
        <span class="queued-text">{{ splitAttachedFiles(q.text).text }}</span>
        <div
          v-if="q.attachments.length > 0 || splitAttachedFiles(q.text).files.length > 0"
          class="queued-attachments"
        >
          <button
            v-for="(file, fIdx) in splitAttachedFiles(q.text).files"
            :key="`t${fIdx}`"
            type="button"
            class="queued-att"
            :title="`View ${file.name}`"
            @click="emit('view-text-file', file)"
          >
            <span class="queued-att-badge">FILE</span>
            <span class="queued-att-label">{{ file.name }}</span>
          </button>
          <button
            v-for="(att, aIdx) in q.attachments"
            :key="aIdx"
            type="button"
            class="queued-att"
            :title="`View ${att.name}`"
            @click="emit('view-attachment', att)"
          >
            <img v-if="isImageAttachment(att)" class="file-chip-thumb" :src="attachmentSrc(att)" :alt="att.name" />
            <span v-else class="queued-att-badge">PDF</span>
            <span class="queued-att-label">{{ att.name }}</span>
          </button>
        </div>
      </div>
      <button
        type="button"
        class="queued-remove"
        title="Remove queued message"
        aria-label="Remove queued message"
        @click="emit('remove', q.id)"
      >
        ×
      </button>
    </li>
  </ol>
</template>

<style scoped>
.queued-list {
  display: flex;
  flex-direction: column;
  gap: 4px;
  max-height: 180px;
  margin: 0;
  padding: 0;
  overflow-y: auto;
  list-style: none;
}

.queued-item {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  padding: 6px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  font-size: 12px;
}

.queued-badge {
  flex: none;
  min-width: 32px;
  padding-top: 1px;
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.04em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.queued-body {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.queued-text {
  color: var(--text-primary);
  white-space: pre-wrap;
  overflow-wrap: anywhere;
}

.queued-attachments {
  display: flex;
  flex-wrap: wrap;
  gap: 4px;
}

.queued-att {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  max-width: 200px;
  padding: 2px 6px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-elevated);
  color: var(--text-secondary);
  font-family: var(--font-mono);
  font-size: 11px;
  cursor: pointer;
}

.queued-att:hover {
  color: var(--text-primary);
}

.file-chip-thumb {
  flex: none;
  width: 18px;
  height: 18px;
  border-radius: 3px;
  object-fit: cover;
}

.queued-att-badge {
  flex: none;
  padding: 1px 3px;
  border-radius: 3px;
  background: var(--accent-muted);
  color: var(--text-primary);
  font-size: 9px;
  font-weight: 600;
}

.queued-att-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.queued-remove {
  flex: none;
  padding: 0 4px;
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 14px;
  line-height: 1;
  cursor: pointer;
}

.queued-remove:hover {
  color: var(--text-primary);
}
</style>
