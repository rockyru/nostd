<script setup lang="ts">
import { computed, nextTick, onBeforeUnmount, onMounted, ref, watch } from 'vue';

export interface PaletteCommand {
  id: string;
  label: string;
  category: string;
  shortcut?: string;
  disabled?: boolean;
  run: () => void | Promise<void>;
}

const props = defineProps<{
  open: boolean;
  commands: PaletteCommand[];
}>();

const emit = defineEmits<{
  (e: 'close'): void;
}>();

const query = ref('');
const selectedIndex = ref(0);
const inputEl = ref<HTMLInputElement | null>(null);

const filtered = computed(() => {
  const q = query.value.trim().toLowerCase();
  const enabled = props.commands.filter((cmd) => !cmd.disabled);
  if (!q) return enabled;
  return enabled.filter((cmd) => {
    const haystack = `${cmd.category} ${cmd.label}`.toLowerCase();
    return q.split(/\s+/).every((part) => haystack.includes(part));
  });
});

watch(
  () => props.open,
  async (isOpen) => {
    if (isOpen) {
      query.value = '';
      selectedIndex.value = 0;
      await nextTick();
      inputEl.value?.focus();
    }
  },
);

watch(filtered, () => {
  selectedIndex.value = 0;
});

function execute(cmd: PaletteCommand | undefined): void {
  if (!cmd || cmd.disabled) return;
  emit('close');
  void cmd.run();
}

function onKeydown(ev: KeyboardEvent): void {
  if (!props.open) return;
  if (ev.key === 'Escape') {
    ev.preventDefault();
    emit('close');
  } else if (ev.key === 'ArrowDown') {
    ev.preventDefault();
    if (filtered.value.length > 0) {
      selectedIndex.value = (selectedIndex.value + 1) % filtered.value.length;
    }
  } else if (ev.key === 'ArrowUp') {
    ev.preventDefault();
    if (filtered.value.length > 0) {
      selectedIndex.value =
        (selectedIndex.value - 1 + filtered.value.length) % filtered.value.length;
    }
  } else if (ev.key === 'Enter') {
    ev.preventDefault();
    execute(filtered.value[selectedIndex.value]);
  }
}

onMounted(() => {
  window.addEventListener('keydown', onKeydown);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown);
});
</script>

<template>
  <Teleport to="body">
    <div
      v-if="open"
      class="palette-backdrop"
      role="dialog"
      aria-modal="true"
      aria-label="Command Palette"
      @mousedown.self="emit('close')"
    >
      <div class="palette-box">
        <div class="palette-input-row">
          <span class="palette-prompt">&gt;</span>
          <input
            ref="inputEl"
            v-model="query"
            type="text"
            class="palette-input"
            placeholder="Type a command or switch view..."
            aria-label="Filter commands"
          />
          <kbd class="palette-esc">ESC</kbd>
        </div>

        <div class="palette-list" role="listbox">
          <button
            v-for="(cmd, idx) in filtered"
            :key="cmd.id"
            type="button"
            role="option"
            class="palette-item"
            :class="{ selected: idx === selectedIndex }"
            :aria-selected="idx === selectedIndex"
            @mouseenter="selectedIndex = idx"
            @click="execute(cmd)"
          >
            <span class="palette-cat">{{ cmd.category }}</span>
            <span class="palette-label">{{ cmd.label }}</span>
            <kbd v-if="cmd.shortcut" class="palette-shortcut">{{ cmd.shortcut }}</kbd>
          </button>
          <div v-if="filtered.length === 0" class="palette-empty">No matching commands</div>
        </div>
      </div>
    </div>
  </Teleport>
</template>

<style scoped>
.palette-backdrop {
  position: fixed;
  inset: 0;
  z-index: 2000;
  background: rgba(0, 0, 0, 0.58);
  backdrop-filter: blur(3px);
  display: flex;
  justify-content: center;
  align-items: flex-start;
  padding-top: 10vh;
}

.palette-box {
  width: min(580px, 92vw);
  max-height: 70vh;
  background: var(--bg-surface);
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  box-shadow: 0 24px 60px rgba(0, 0, 0, 0.55);
  display: flex;
  flex-direction: column;
  overflow: hidden;
}

.palette-input-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 10px 14px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border-subtle);
}

.palette-prompt {
  color: var(--accent);
  font-family: var(--font-mono);
  font-weight: 700;
}

.palette-input {
  flex: 1;
  background: transparent;
  border: none;
  color: var(--text-primary);
  font-size: 13px;
  outline: none;
}

.palette-esc,
.palette-shortcut {
  font-family: var(--font-mono);
  font-size: 10px;
  padding: 2px 6px;
  border-radius: 4px;
  background: var(--bg-surface);
  border: 1px solid var(--border-strong);
  color: var(--text-muted);
}

.palette-list {
  overflow-y: auto;
  padding: 6px;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.palette-item {
  display: flex;
  align-items: center;
  gap: 10px;
  width: 100%;
  text-align: left;
  padding: 7px 10px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}

.palette-item.selected {
  background: var(--bg-hover);
}

.palette-cat {
  font-size: 10px;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
  min-width: 72px;
}

.palette-label {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.palette-empty {
  padding: 16px;
  text-align: center;
  color: var(--text-muted);
  font-size: 12px;
}
</style>
