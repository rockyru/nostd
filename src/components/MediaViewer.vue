<script setup lang="ts">
import { computed, onBeforeUnmount, ref, watch } from 'vue';
import type { EditorTab } from '../stores/workspace';

/** Read-only editor view for image, PDF and unsupported binary tabs. */

const props = defineProps<{
  tab: EditorTab;
}>();

const zoomFit = ref(true);

function base64ToBlob(data: string, mime: string): Blob {
  const bin = atob(data);
  const bytes = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i += 1) bytes[i] = bin.charCodeAt(i);
  return new Blob([bytes], { type: mime });
}

// Images and PDFs render through a blob: URL (data: URLs are blocked for
// frames by the CSP, and blobs avoid huge attribute strings).
const objectUrl = ref<string | null>(null);
function revoke(): void {
  if (objectUrl.value) URL.revokeObjectURL(objectUrl.value);
  objectUrl.value = null;
}
watch(
  () => props.tab.media,
  (media) => {
    revoke();
    if (!media) return;
    try {
      objectUrl.value = URL.createObjectURL(base64ToBlob(media.dataBase64, media.mimeType));
    } catch {
      objectUrl.value = null;
    }
  },
  { immediate: true },
);
onBeforeUnmount(revoke);

const sizeLabel = computed(() => {
  const bytes = props.tab.media?.sizeBytes;
  if (bytes === undefined) return '';
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${(bytes / 1024).toFixed(1)} KB`;
  return `${(bytes / (1024 * 1024)).toFixed(1)} MB`;
});
</script>

<template>
  <div class="media-viewer" :data-view="tab.view">
    <div class="media-bar">
      <span class="media-label" :title="tab.relativePath">{{ tab.relativePath }}</span>
      <span v-if="sizeLabel" class="media-meta">{{ sizeLabel }}</span>
      <button
        v-if="tab.view === 'image' && objectUrl"
        type="button"
        class="media-btn"
        @click="zoomFit = !zoomFit"
      >
        {{ zoomFit ? 'Actual size' : 'Fit' }}
      </button>
    </div>

    <div v-if="tab.view === 'image' && objectUrl" class="media-body image" :class="{ fit: zoomFit }">
      <img class="media-image" :src="objectUrl" :alt="tab.name" />
    </div>
    <iframe
      v-else-if="tab.view === 'pdf' && objectUrl"
      class="media-pdf"
      :src="objectUrl"
      :title="tab.name"
    />
    <div v-else class="media-empty" data-testid="unsupported-file">
      <strong>Can't display {{ tab.name }}</strong>
      <span>
        This is a binary file. The editor shows text files, images (PNG, JPG, GIF, WebP, BMP, ICO,
        AVIF), PDFs and SVGs.
      </span>
    </div>
  </div>
</template>

<style scoped>
.media-viewer {
  display: flex;
  flex-direction: column;
  height: 100%;
  width: 100%;
  background: var(--bg-canvas);
  color: var(--text-primary);
}

.media-bar {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 6px 12px;
  border-bottom: 1px solid var(--border-subtle);
  font-size: 12px;
}

.media-label {
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
  color: var(--text-secondary);
}

.media-meta {
  color: var(--text-secondary);
}

.media-btn {
  margin-left: auto;
  padding: 2px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}

.media-body.image {
  flex: 1;
  overflow: auto;
  display: flex;
  align-items: flex-start;
  justify-content: center;
  padding: 16px;
  background: repeating-conic-gradient(var(--bg-elevated) 0% 25%, transparent 0% 50%) 50% / 16px 16px;
}

.media-body.image.fit {
  align-items: center;
}

.media-body.image.fit .media-image {
  max-width: 100%;
  max-height: 100%;
  object-fit: contain;
}

.media-pdf {
  flex: 1;
  width: 100%;
  border: 0;
  background: #fff;
}

.media-empty {
  flex: 1;
  display: flex;
  flex-direction: column;
  align-items: center;
  justify-content: center;
  gap: 6px;
  padding: 24px;
  text-align: center;
  color: var(--text-secondary);
  font-size: 13px;
}

.media-empty strong {
  color: var(--text-primary);
}
</style>
