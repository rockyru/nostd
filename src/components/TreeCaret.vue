<script setup lang="ts">
/** Caret for expandable tree rows: points right, turns down when open. */
defineProps<{ open: boolean }>();
</script>

<template>
  <svg
    class="tree-caret"
    :class="{ open }"
    width="12"
    height="12"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="2.2"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <path d="m9 6 6 6-6 6" />
  </svg>
</template>

<style scoped>
.tree-caret {
  display: block;
  flex-shrink: 0;
  transition: transform 120ms ease;
}

.tree-caret.open {
  transform: rotate(90deg);
}
</style>
