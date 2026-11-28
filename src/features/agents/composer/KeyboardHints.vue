<script setup lang="ts">
defineProps<{ hasPendingApproval: boolean; running: boolean }>();
</script>

<template>
  <div class="cmp-hints">
    <span v-if="hasPendingApproval">⌘↵ Allow once · ⇧⌘↵ Always allow</span>
    <span v-else-if="running">↵ Queue message · Esc Stop reply</span>
    <span v-else>↵ Send · ⇧↵ New line · / Commands</span>
  </div>
</template>

<style scoped>
.cmp-hints {
  padding: 0 4px;
  font-size: 11px;
  color: var(--text-muted);
}
</style>
