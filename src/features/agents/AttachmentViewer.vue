<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import type { PromptAttachment } from '../../ipc/types';
import { attachmentSrc, isImageAttachment, type InlineFile } from '../../utils/attachments';

/** Full-size viewer for image / PDF / text prompt attachments. */

const props = defineProps<{
  attachment: PromptAttachment | null;
  textFile?: InlineFile | null;
}>();

const emit = defineEmits<{
  (e: 'close'): void;
}>();

const isImage = computed(() => !!props.attachment && isImageAttachment(props.attachment));

// PDFs render through a blob: URL (data: URLs are blocked for frames).
const pdfUrl = ref<string | null>(null);

function revokePdf(): void {
  if (pdfUrl.value) URL.revokeObjectURL(pdfUrl.value);
  pdfUrl.value = null;
}

function base64ToBlob(data: string, mime: string): Blob {
  const bin = atob(data);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return new Blob([bytes], { type: mime });
}

watch(
  () => props.attachment,
  (att) => {
    revokePdf();
    if (att && !isImageAttachment(att)) {
      try {
        pdfUrl.value = URL.createObjectURL(base64ToBlob(att.data, att.mimeType));
      } catch {
        pdfUrl.value = null;
      }
    }
  },
  { immediate: true },
);

function onKey(ev: KeyboardEvent): void {
  if (ev.key === 'Escape' && (props.attachment || props.textFile)) {
    ev.stopPropagation();
    emit('close');
  }
}

onMounted(() => window.addEventListener('keydown', onKey, true));
onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKey, true);
  revokePdf();
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="attachment"
      class="av-backdrop"
      role="dialog"
      aria-modal="true"
      :aria-label="`Preview ${attachment.name}`"
      @click.self="emit('close')"
    >
      <div class="av-panel" :class="{ pdf: !isImage }">
        <div class="av-head">
          <span class="av-name" :title="attachment.name">{{ attachment.name }}</span>
          <button type="button" class="av-close" aria-label="Close preview" @click="emit('close')">
            ×
          </button>
        </div>
        <div class="av-body">
          <img v-if="isImage" class="av-image" :src="attachmentSrc(attachment)" :alt="attachment.name" />
          <iframe
            v-else-if="pdfUrl"
            class="av-pdf"
            :src="pdfUrl"
            :title="attachment.name"
          />
          <div v-else class="av-error">Unable to display this file.</div>
        </div>
      </div>
    </div>
    <div
      v-else-if="textFile"
      class="av-backdrop"
      role="dialog"
      aria-modal="true"
      :aria-label="`Preview ${textFile.name}`"
      @click.self="emit('close')"
    >
      <div class="av-panel pdf">
        <div class="av-head">
          <span class="av-name" :title="textFile.name">{{ textFile.name }}</span>
          <button type="button" class="av-close" aria-label="Close preview" @click="emit('close')">
            ×
          </button>
        </div>
        <div class="av-body">
          <pre class="av-text">{{ textFile.content }}</pre>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.av-backdrop {
  position: fixed;
  inset: 0;
  z-index: 1000;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 32px;
  background: rgba(0, 0, 0, 0.72);
}

.av-panel {
  display: flex;
  flex-direction: column;
  max-width: 100%;
  max-height: 100%;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: var(--bg-elevated);
  box-shadow: 0 20px 48px rgba(0, 0, 0, 0.5);
  overflow: hidden;
}

.av-panel.pdf {
  width: min(960px, 100%);
  height: 100%;
}

.av-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 12px;
  padding: 6px 8px 6px 12px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
  color: var(--text-secondary);
}

.av-name {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  font-family: var(--font-mono);
}

.av-close {
  border: none;
  background: transparent;
  color: var(--text-muted);
  font-size: 18px;
  line-height: 1;
  padding: 2px 6px;
  border-radius: 4px;
  cursor: pointer;
}

.av-close:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.av-body {
  flex: 1;
  min-height: 0;
  display: flex;
  align-items: center;
  justify-content: center;
  background: var(--bg-canvas);
}

.av-image {
  display: block;
  max-width: calc(100vw - 66px);
  max-height: calc(100vh - 110px);
  object-fit: contain;
}

.av-pdf {
  width: 100%;
  height: 100%;
  border: none;
  background: #fff;
}

.av-text {
  box-sizing: border-box;
  width: 100%;
  height: 100%;
  margin: 0;
  padding: 12px 14px;
  overflow: auto;
  font-family: var(--font-mono);
  font-size: 12px;
  line-height: 1.5;
  white-space: pre-wrap;
  word-break: break-word;
  color: var(--text-primary);
}

.av-error {
  padding: 24px;
  font-size: 12px;
  color: var(--text-muted);
}
</style>
