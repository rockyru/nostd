<script setup lang="ts">
import { onBeforeUnmount, watch } from 'vue';
import { activeConfirm, resolveConfirm } from '../utils/confirm';

function onKeyDown(ev: KeyboardEvent): void {
  if (!activeConfirm.value) return;
  if (ev.key === 'Escape') {
    ev.preventDefault();
    resolveConfirm(false);
  } else if (ev.key === 'Enter') {
    ev.preventDefault();
    resolveConfirm(true);
  }
}

watch(activeConfirm, (val) => {
  if (val) {
    window.addEventListener('keydown', onKeyDown);
  } else {
    window.removeEventListener('keydown', onKeyDown);
  }
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeyDown);
});
</script>

<template>
  <div v-if="activeConfirm" class="confirm-backdrop" @click.self="resolveConfirm(false)">
    <div
      class="confirm-dialog"
      role="alertdialog"
      aria-modal="true"
      :aria-labelledby="'confirm-title'"
    >
      <h3 id="confirm-title" class="confirm-title">{{ activeConfirm.title }}</h3>
      <p class="confirm-message">{{ activeConfirm.message }}</p>
      <div class="confirm-actions">
        <button type="button" class="btn-cancel" @click="resolveConfirm(false)">
          Cancel
        </button>
        <button
          type="button"
          class="btn-confirm"
          :class="{ danger: activeConfirm.danger }"
          @click="resolveConfirm(true)"
        >
          {{ activeConfirm.confirmLabel ?? 'Confirm' }}
        </button>
      </div>
    </div>
  </div>
</template>

<style scoped>
.confirm-backdrop {
  position: fixed;
  inset: 0;
  background: rgba(0, 0, 0, 0.58);
  display: flex;
  align-items: center;
  justify-content: center;
  z-index: 200;
}

.confirm-dialog {
  width: min(400px, 90vw);
  background: var(--bg-elevated);
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  padding: 16px 18px;
  box-shadow: 0 18px 42px rgba(0, 0, 0, 0.55);
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.confirm-title {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
  color: var(--text-primary);
}

.confirm-message {
  margin: 0;
  font-size: 12.5px;
  line-height: 1.5;
  color: var(--text-secondary);
  word-break: break-word;
}

.confirm-actions {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  margin-top: 6px;
}

.btn-cancel,
.btn-confirm {
  border-radius: 6px;
  padding: 6px 12px;
  font-size: 12px;
  font-weight: 500;
  cursor: pointer;
}

.btn-cancel {
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
  color: var(--text-secondary);
}

.btn-cancel:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.btn-confirm {
  border: none;
  background: var(--accent-muted);
  color: var(--text-primary);
}

.btn-confirm:hover {
  filter: brightness(1.1);
}

.btn-confirm.danger {
  background: rgba(239, 68, 68, 0.22);
  color: #fca5a5;
}

.btn-confirm.danger:hover {
  background: rgba(239, 68, 68, 0.34);
}
</style>
