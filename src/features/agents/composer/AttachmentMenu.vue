<script setup lang="ts">
import { ref } from 'vue';
import { usePopover } from './usePopover';

const emit = defineEmits<{
  (e: 'slash-commands'): void;
  (e: 'files-selected', event: Event): void;
}>();

const rootRef = ref<HTMLElement | null>(null);
const inputRef = ref<HTMLInputElement | null>(null);
const { open, toggle, close, onKeydown } = usePopover(rootRef);

function openSlash(): void {
  close();
  emit('slash-commands');
}

function pickFiles(): void {
  close();
  inputRef.value?.click();
}
</script>

<template>
  <div ref="rootRef" class="cmp-pop-wrap" @keydown="onKeydown">
    <button
      type="button"
      class="cmp-plus"
      :aria-expanded="open"
      aria-haspopup="menu"
      aria-label="Add attachments or commands"
      title="Attach images or files, or browse slash commands"
      @click="toggle"
    >
      <svg viewBox="0 0 16 16" width="15" height="15" aria-hidden="true">
        <path d="M8 3v10M3 8h10" fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" />
      </svg>
    </button>
    <div v-if="open" class="cmp-menu" role="menu" aria-label="Insert into prompt">
      <button type="button" role="menuitem" class="cmp-menu-item" @click="pickFiles">
        <span class="cmp-menu-badge" aria-hidden="true">
          <svg viewBox="0 0 24 24" width="13" height="13" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round">
            <path d="M21.44 11.05l-9.19 9.19a6 6 0 0 1-8.49-8.49l9.19-9.19a4 4 0 0 1 5.66 5.66l-9.2 9.19a2 2 0 0 1-2.83-2.83l8.49-8.48" />
          </svg>
        </span>
        <span class="cmp-menu-copy">
          <span class="cmp-menu-title">Attach images or files</span>
          <span class="cmp-menu-sub">Images, PDF, DOCX, code, text. You can also paste or drop them.</span>
        </span>
      </button>
      <button type="button" role="menuitem" class="cmp-menu-item" @click="openSlash">
        <span class="cmp-menu-badge" aria-hidden="true">/</span>
        <span class="cmp-menu-copy">
          <span class="cmp-menu-title">Slash commands</span>
          <span class="cmp-menu-sub">Quick and provider commands</span>
        </span>
      </button>
    </div>
    <input ref="inputRef" type="file" multiple class="cmp-file-input" @change="emit('files-selected', $event)" />
  </div>
</template>

<style scoped>
.cmp-plus {
  display: grid;
  place-items: center;
  width: 28px;
  height: 28px;
  padding: 0;
  border: 1px solid transparent;
  border-radius: 6px;
  background: transparent;
  color: var(--text-secondary);
  cursor: pointer;
}

.cmp-plus:hover,
.cmp-plus[aria-expanded='true'] {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.cmp-plus:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 1px;
}

.cmp-menu-badge {
  display: inline-flex;
  flex: none;
  align-items: center;
  justify-content: center;
  width: 26px;
  height: 22px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--accent);
  font-family: var(--font-mono);
  font-size: 11px;
  font-weight: 600;
}

.cmp-file-input {
  display: none;
}
</style>
