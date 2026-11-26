<script setup lang="ts">
import { computed } from 'vue';

const props = defineProps<{
  name: string;
  isDir: boolean;
  expanded?: boolean;
}>();

const kind = computed(() => {
  if (props.isDir) return props.expanded ? 'folder-open' : 'folder';
  const lower = props.name.toLowerCase();
  if (lower.endsWith('.vue')) return 'vue';
  if (lower.endsWith('.ts') || lower.endsWith('.tsx') || lower.endsWith('.mts')) return 'ts';
  if (
    lower.endsWith('.js') ||
    lower.endsWith('.jsx') ||
    lower.endsWith('.mjs') ||
    lower.endsWith('.cjs')
  ) {
    return 'js';
  }
  if (lower.endsWith('.rs')) return 'rs';
  if (lower.endsWith('.json') || lower.endsWith('.jsonc')) return 'json';
  if (lower.endsWith('.toml') || lower.endsWith('.yaml') || lower.endsWith('.yml')) return 'config';
  if (lower.endsWith('.md') || lower.endsWith('.mdx')) return 'md';
  if (
    lower.endsWith('.html') ||
    lower.endsWith('.css') ||
    lower.endsWith('.scss') ||
    lower.endsWith('.svg')
  ) {
    return 'web';
  }
  if (lower.endsWith('.sh') || lower.endsWith('.zsh') || lower.endsWith('.bash')) return 'shell';
  if (lower.endsWith('.lock') || lower.startsWith('.git') || lower.startsWith('.env')) {
    return 'lock';
  }
  return 'file';
});
</script>

<template>
  <svg
    class="file-icon"
    :class="`kind-${kind}`"
    width="14"
    height="14"
    viewBox="0 0 24 24"
    fill="none"
    stroke="currentColor"
    stroke-width="1.8"
    stroke-linecap="round"
    stroke-linejoin="round"
    aria-hidden="true"
  >
    <template v-if="kind === 'folder'">
      <path d="M3 7a2 2 0 0 1 2-2h4l2 2h8a2 2 0 0 1 2 2v8a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2V7Z" />
    </template>
    <template v-else-if="kind === 'folder-open'">
      <path d="m6 14 1.5-2.9A2 2 0 0 1 9.24 10H20a2 2 0 0 1 1.94 2.5l-1.54 6a2 2 0 0 1-1.95 1.5H4a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h3.9a2 2 0 0 1 1.69.9l.81 1.2a2 2 0 0 0 1.67.9H18a2 2 0 0 1 2 2v2" />
    </template>
    <template v-else-if="kind === 'vue'">
      <path d="M2 4l10 17L22 4h-4l-6 10L6 4H2Z" />
      <path d="M7 4l5 8.5L17 4" />
    </template>
    <template v-else-if="kind === 'ts' || kind === 'js'">
      <rect x="3" y="3" width="18" height="18" rx="3" />
      <path d="M8 10h8M12 10v7" v-if="kind === 'ts'" />
      <path d="M10 10v5a2 2 0 0 1-2 2M15 11a2 2 0 0 1 2 2c0 2-3 1.5-3 3.5a1.5 1.5 0 0 0 3 .5" v-else />
    </template>
    <template v-else-if="kind === 'rs'">
      <circle cx="12" cy="12" r="7" />
      <path d="M12 3v3M12 18v3M3 12h3M18 12h3" />
    </template>
    <template v-else-if="kind === 'json'">
      <path d="M8 4c-2 0-2 2-2 4s-2 4-2 4 2 2 2 4 0 4 2 4" />
      <path d="M16 4c2 0 2 2 2 4s2 4 2 4-2 2-2 4 0 4-2 4" />
    </template>
    <template v-else-if="kind === 'config'">
      <line x1="4" y1="7" x2="20" y2="7" />
      <line x1="4" y1="12" x2="20" y2="12" />
      <line x1="4" y1="17" x2="14" y2="17" />
    </template>
    <template v-else-if="kind === 'md'">
      <rect x="3" y="5" width="18" height="14" rx="2" />
      <path d="M7 15V9l2.5 3L12 9v6M16 9v6m0 0-2-2m2 2 2-2" />
    </template>
    <template v-else-if="kind === 'web'">
      <polyline points="16 18 22 12 16 6" />
      <polyline points="8 6 2 12 8 18" />
    </template>
    <template v-else-if="kind === 'shell'">
      <polyline points="4 17 10 11 4 5" />
      <line x1="12" y1="19" x2="20" y2="19" />
    </template>
    <template v-else-if="kind === 'lock'">
      <rect x="5" y="11" width="14" height="10" rx="2" />
      <path d="M8 11V7a4 4 0 0 1 8 0v4" />
    </template>
    <template v-else>
      <path d="M14 2H6a2 2 0 0 0-2 2v16a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2V8Z" />
      <polyline points="14 2 14 8 20 8" />
    </template>
  </svg>
</template>

<style scoped>
.file-icon {
  flex-shrink: 0;
}
.kind-folder,
.kind-folder-open {
  color: var(--accent);
}
.kind-vue {
  color: #42b883;
}
.kind-ts {
  color: #4ea1ff;
}
.kind-js {
  color: #f0c94d;
}
.kind-rs {
  color: #e29268;
}
.kind-json {
  color: #d4c45c;
}
.kind-config {
  color: #b497ff;
}
.kind-md {
  color: #6bb5ff;
}
.kind-web {
  color: #f07bb5;
}
.kind-shell {
  color: #9bb3c7;
}
.kind-lock,
.kind-file {
  color: var(--text-muted);
}
</style>
