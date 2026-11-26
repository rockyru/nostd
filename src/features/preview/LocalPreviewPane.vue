<script setup lang="ts">
import { ref } from 'vue';
import { formatIpcError, runtimeValidatePreviewUrl } from '../../ipc/client';

const emit = defineEmits<{
  close: [];
}>();

const inputUrl = ref('http://localhost:5173');
const activeUrl = ref<string | null>(null);
const error = ref<string | null>(null);
const frameKey = ref(0);

async function openPreview(): Promise<void> {
  error.value = null;
  try {
    const validated = await runtimeValidatePreviewUrl(inputUrl.value);
    activeUrl.value = validated;
    frameKey.value += 1;
  } catch (err) {
    error.value = formatIpcError(err);
  }
}
</script>

<template>
  <section class="preview-pane">
    <header class="preview-bar">
      <span class="preview-title">LOCALHOST PREVIEW</span>
      <input
        v-model="inputUrl"
        type="url"
        class="preview-input"
        placeholder="http://localhost:5173"
        aria-label="Localhost preview URL"
        @keydown.enter="openPreview"
      />
      <button type="button" class="mini-btn" @click="openPreview">Load</button>
      <button v-if="activeUrl" type="button" class="mini-btn" @click="frameKey += 1">
        Reload
      </button>
      <button type="button" class="mini-btn" @click="emit('close')">Close</button>
    </header>

    <div v-if="error" class="preview-error">
      {{ error }}
    </div>

    <div v-if="!activeUrl" class="preview-empty">
      Enter a <code>http://localhost</code> or <code>http://127.0.0.1</code> URL to preview a
      local dev server inside nostd.
    </div>

    <iframe
      v-else
      :key="frameKey"
      :src="activeUrl"
      title="Localhost Dev Preview"
      class="preview-frame"
      sandbox="allow-scripts allow-same-origin allow-forms allow-popups"
    />
  </section>
</template>

<style scoped>
.preview-pane {
  display: flex;
  flex-direction: column;
  width: 42%;
  min-width: 300px;
  border-left: 1px solid var(--border-subtle);
  background: var(--bg-app);
}

.preview-bar {
  display: flex;
  align-items: center;
  gap: 6px;
  padding: 6px 8px;
  border-bottom: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.preview-title {
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.05em;
  color: var(--text-muted);
  white-space: nowrap;
}

.preview-input {
  flex: 1;
  min-width: 120px;
  height: 24px;
  padding: 0 8px;
  border-radius: 4px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-input);
  color: var(--text-primary);
  font-size: 11px;
  font-family: var(--font-mono);
}

.mini-btn {
  height: 24px;
  padding: 0 8px;
  border-radius: 4px;
  border: none;
  background: var(--bg-hover);
  color: var(--text-primary);
  font-size: 11px;
  cursor: pointer;
}

.preview-error {
  padding: 6px 10px;
  font-size: 11px;
  color: #f87171;
  background: rgba(239, 68, 68, 0.12);
}

.preview-empty {
  flex: 1;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 20px;
  text-align: center;
  font-size: 12px;
  color: var(--text-muted);
}

.preview-frame {
  flex: 1;
  width: 100%;
  border: none;
  background: #ffffff;
}
</style>
