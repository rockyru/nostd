<script setup lang="ts">
import type { AgentProviderId } from '../ipc/types';

withDefaults(
  defineProps<{
    provider: AgentProviderId | string;
    size?: number;
  }>(),
  { size: 14 },
);

// Claude spark: 12 rays of alternating length radiating from the centre.
const CLAUDE_RAYS = Array.from({ length: 12 }, (_, i) => ({
  angle: i * 30,
  len: i % 2 === 0 ? 10 : 7.5,
}));

// Codex (OpenAI-style) blossom: six interlocking capsules rotated around the centre.
const CODEX_PETALS = [0, 60, 120, 180, 240, 300];
</script>

<template>
  <svg
    class="provider-icon"
    :width="size"
    :height="size"
    viewBox="0 0 24 24"
    aria-hidden="true"
    focusable="false"
  >
    <template v-if="provider === 'claude-terminal' || provider === 'anthropic-api'">
      <g fill="#D97757">
        <rect
          v-for="ray in CLAUDE_RAYS"
          :key="ray.angle"
          x="10.9"
          :y="12 - ray.len"
          width="2.2"
          :height="ray.len"
          rx="1.1"
          :transform="`rotate(${ray.angle} 12 12)`"
        />
      </g>
    </template>

    <template v-else-if="provider === 'codex' || provider === 'openai-api'">
      <g fill="none" stroke="currentColor" stroke-width="1.6">
        <rect
          v-for="deg in CODEX_PETALS"
          :key="deg"
          x="9.25"
          y="2.5"
          width="5.5"
          height="11"
          rx="2.75"
          :transform="`rotate(${deg} 12 12)`"
        />
      </g>
    </template>

    <template v-else-if="provider === 'antigravity'">
      <defs>
        <linearGradient id="nostd-antigravity-grad" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0" stop-color="#4285F4" />
          <stop offset="0.38" stop-color="#EA4335" />
          <stop offset="0.68" stop-color="#FBBC04" />
          <stop offset="1" stop-color="#34A853" />
        </linearGradient>
      </defs>
      <path
        d="M3.5 20.5C6.5 20.5 8 4 12 4s5.5 16.5 8.5 16.5"
        fill="none"
        stroke="url(#nostd-antigravity-grad)"
        stroke-width="3.2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </template>

    <template v-else-if="provider === 'openrouter'">
      <g fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
        <circle cx="5.5" cy="12" r="2.2" />
        <circle cx="18.5" cy="6.5" r="2.2" />
        <circle cx="18.5" cy="17.5" r="2.2" />
        <path d="M7.6 11.2L16.4 7.3M7.6 12.8L16.4 16.7" />
      </g>
    </template>

    <template v-else-if="provider === 'local'">
      <g fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round">
        <rect x="4.5" y="6.5" width="15" height="11" rx="3" />
        <path d="M8 6.5V4.2M16 6.5V4.2" />
        <circle cx="9.5" cy="12" r="1" fill="currentColor" />
        <circle cx="14.5" cy="12" r="1" fill="currentColor" />
      </g>
    </template>

    <template v-else>
      <g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round">
        <rect x="6" y="6" width="12" height="12" rx="2" />
        <rect x="9.5" y="9.5" width="5" height="5" rx="1" />
        <path d="M9 3v3M15 3v3M9 18v3M15 18v3M3 9h3M3 15h3M18 9h3M18 15h3" />
      </g>
    </template>
  </svg>
</template>

<style scoped>
.provider-icon {
  flex-shrink: 0;
  display: block;
}
</style>
