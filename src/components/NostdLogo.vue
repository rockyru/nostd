<script setup lang="ts">
import { computed } from 'vue';

const props = withDefaults(
  defineProps<{
    size?: number;
    accentBridge?: boolean;
  }>(),
  {
    size: 24,
    accentBridge: true,
  },
);

const isSmallScale = computed(() => props.size < 24);
const bridgeFill = computed(() => (props.accentBridge ? 'var(--phosphor)' : 'currentColor'));
</script>

<template>
  <svg
    :width="size"
    :height="size"
    viewBox="0 0 64 64"
    fill="none"
    aria-label="nostd. symbol"
  >
    <template v-if="isSmallScale">
      <path d="M8 8H22L30 24H18V56H8V8Z" fill="currentColor" />
      <path d="M22 28H34L42 44H30L22 28Z" :fill="bridgeFill" />
      <path d="M46 8H56V56H42L34 40H46V8Z" fill="currentColor" />
    </template>
    <template v-else>
      <path
        d="M8 10C8 8.89543 8.89543 8 10 8H22L30 24H18V56H10C8.89543 56 8 55.1046 8 54V10Z"
        fill="currentColor"
      />
      <path d="M22 28H34L42 44H30L22 28Z" :fill="bridgeFill" />
      <path
        d="M46 8H54C55.1046 8 56 8.89543 56 10V54C56 55.1046 55.1046 56 54 56H42L34 40H46V8Z"
        fill="currentColor"
      />
    </template>
  </svg>
</template>
