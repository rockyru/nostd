<script setup lang="ts">
import { useId } from 'vue';
import type { AgentProviderId } from '../ipc/types';

withDefaults(
  defineProps<{
    provider: AgentProviderId | string;
    size?: number;
  }>(),
  { size: 14 },
);

const gradId = `nostd-agy-${useId()}`;

// Claude's mark, from Simple Icons (CC0 1.0).
const CLAUDE_PATH =
  'm4.7144 15.9555 4.7174-2.6471.079-.2307-.079-.1275h-.2307l-.7893-.0486-2.6956-.0729-2.3375-.0971-2.2646-.1214-.5707-.1215-.5343-.7042.0546-.3522.4797-.3218.686.0608 1.5179.1032 2.2767.1578 1.6514.0972 2.4468.255h.3886l.0546-.1579-.1336-.0971-.1032-.0972L6.973 9.8356l-2.55-1.6879-1.3356-.9714-.7225-.4918-.3643-.4614-.1578-1.0078.6557-.7225.8803.0607.2246.0607.8925.686 1.9064 1.4754 2.4893 1.8336.3643.3035.1457-.1032.0182-.0728-.164-.2733-1.3539-2.4467-1.445-2.4893-.6435-1.032-.17-.6194c-.0607-.255-.1032-.4674-.1032-.7285L6.287.1335 6.6997 0l.9957.1336.419.3642.6192 1.4147 1.0018 2.2282 1.5543 3.0296.4553.8985.2429.8318.091.255h.1579v-.1457l.1275-1.706.2368-2.0947.2307-2.6957.0789-.7589.3764-.9107.7468-.4918.5828.2793.4797.686-.0668.4433-.2853 1.8517-.5586 2.9021-.3643 1.9429h.2125l.2429-.2429.9835-1.3053 1.6514-2.0643.7286-.8196.85-.9046.5464-.4311h1.0321l.759 1.1293-.34 1.1657-1.0625 1.3478-.8804 1.1414-1.2628 1.7-.7893 1.36.0729.1093.1882-.0183 2.8535-.607 1.5421-.2794 1.8396-.3157.8318.3886.091.3946-.3278.8075-1.967.4857-2.3072.4614-3.4364.8136-.0425.0304.0486.0607 1.5482.1457.6618.0364h1.621l3.0175.2247.7892.522.4736.6376-.079.4857-1.2142.6193-1.6393-.3886-3.825-.9107-1.3113-.3279h-.1822v.1093l1.0929 1.0686 2.0035 1.8092 2.5075 2.3314.1275.5768-.3218.4554-.34-.0486-2.2039-1.6575-.85-.7468-1.9246-1.621h-.1275v.17l.4432.6496 2.3436 3.5214.1214 1.0807-.17.3521-.6071.2125-.6679-.1214-1.3721-1.9246L14.38 17.959l-1.1414-1.9428-.1397.079-.674 7.2552-.3156.3703-.7286.2793-.6071-.4614-.3218-.7468.3218-1.4753.3886-1.9246.3157-1.53.2853-1.9004.17-.6314-.0121-.0425-.1397.0182-1.4328 1.9672-2.1796 2.9446-1.7243 1.8456-.4128.164-.7164-.3704.0667-.6618.4008-.5889 2.386-3.0357 1.4389-1.882.929-1.0868-.0062-.1579h-.0546l-6.3385 4.1164-1.1293.1457-.4857-.4554.0608-.7467.2307-.2429 1.9064-1.3114Z';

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
      <!-- Claude mark (Simple Icons, CC0). -->
      <path fill="#D97757" :d="CLAUDE_PATH" />
    </template>

    <template v-else-if="provider === 'codex' || provider === 'openai-api'">
      <g fill="none" stroke="#10A37F" stroke-width="1.6">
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
        <linearGradient :id="gradId" x1="0" y1="0" x2="1" y2="0">
          <stop offset="0" stop-color="#4285F4" />
          <stop offset="0.38" stop-color="#EA4335" />
          <stop offset="0.68" stop-color="#FBBC04" />
          <stop offset="1" stop-color="#34A853" />
        </linearGradient>
      </defs>
      <path
        d="M3.5 20.5C6.5 20.5 8 4 12 4s5.5 16.5 8.5 16.5"
        fill="none"
        :stroke="`url(#${gradId})`"
        stroke-width="3.2"
        stroke-linecap="round"
        stroke-linejoin="round"
      />
    </template>

    <template v-else-if="provider === 'openrouter'">
      <g fill="none" stroke="#6366F1" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round">
        <circle cx="5.5" cy="12" r="2.2" />
        <circle cx="18.5" cy="6.5" r="2.2" />
        <circle cx="18.5" cy="17.5" r="2.2" />
        <path d="M7.6 11.2L16.4 7.3M7.6 12.8L16.4 16.7" />
      </g>
    </template>

    <template v-else-if="provider === 'local'">
      <g fill="none" stroke="#38BDF8" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round">
        <path d="M12 3.5L19.5 7.75v8.5L12 20.5l-7.5-4.25v-8.5L12 3.5Z" />
        <path d="M12 12l7.5-4.25M12 12v8.5M12 12L4.5 7.75" />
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
