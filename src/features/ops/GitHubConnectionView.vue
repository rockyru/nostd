<script setup lang="ts">
import { ref, watch } from 'vue';
import { useGitHubStore } from '../../stores/github';
import { requestConfirm } from '../../utils/confirm';
import OpsIcon from './OpsIcon.vue';

const github = useGitHubStore();

const editing = ref(false);
const ownerInput = ref('');
const repoInput = ref('');

watch(
  () => github.binding,
  (b) => {
    if (b) {
      ownerInput.value = b.owner;
      repoInput.value = b.repo;
    } else if (github.detectedSlug) {
      ownerInput.value = github.detectedSlug.owner;
      repoInput.value = github.detectedSlug.repo;
    }
  },
  { immediate: true },
);

async function onSave(): Promise<void> {
  const ok = await github.bindRepository(ownerInput.value, repoInput.value);
  if (ok) {
    editing.value = false;
    void github.refreshAll();
  }
}

async function onUnbind(): Promise<void> {
  const ok = await requestConfirm({
    title: 'Unbind repository',
    message: `Remove GitHub repository binding for ${github.repoSlug}?`,
    confirmLabel: 'Unbind',
    danger: true,
  });
  if (ok) void github.clearBinding();
}

function resetTime(epochSecs: number | null | undefined): string {
  if (!epochSecs) return '';
  return new Date(epochSecs * 1000).toLocaleTimeString(undefined, {
    hour: 'numeric',
    minute: '2-digit',
  });
}
</script>

<template>
  <div class="conn">
    <section class="card">
      <div class="card-head">
        <OpsIcon name="github" :size="16" />
        <h3>GitHub</h3>
        <span class="pill" :class="github.authStatus?.authenticated ? 'ok' : 'warn'">
          {{ github.authStatus?.authenticated ? 'Authenticated' : 'Sign-in needed' }}
        </span>
        <button
          type="button"
          class="icon-btn"
          title="Re-check authentication"
          aria-label="Re-check authentication"
          @click="github.refreshAuthStatus()"
        >
          <OpsIcon name="refresh" :size="13" />
        </button>
      </div>
      <dl class="meta">
        <dt>Account</dt>
        <dd>{{ github.authStatus?.username ? `@${github.authStatus.username}` : '—' }}</dd>
        <dt>Host</dt>
        <dd>{{ github.authStatus?.host ?? 'github.com' }}</dd>
        <dt>Access</dt>
        <dd>Read-only (via <code>gh</code> CLI); dispatch and rerun ask first</dd>
      </dl>
      <p v-if="!github.authStatus?.authenticated" class="hint">
        Run <code>gh auth login</code> in a terminal, then re-check.
      </p>
    </section>

    <section class="card">
      <div class="card-head">
        <h3>Repository</h3>
        <button type="button" class="text-btn" @click="editing = !editing">
          {{ editing ? 'Cancel' : github.binding ? 'Change' : 'Bind' }}
        </button>
      </div>
      <div v-if="github.repoSlug" class="repo">
        <span class="mono">{{ github.repoSlug }}</span>
        <span class="muted">{{ github.binding?.source === 'detected' ? 'detected from git remote' : 'set manually' }}</span>
      </div>
      <p v-else class="hint">No repository bound to this workspace.</p>
      <form v-if="editing" class="bind-form" @submit.prevent="onSave">
        <input v-model="ownerInput" type="text" class="text-input" placeholder="owner" aria-label="Owner" required />
        <span class="slash">/</span>
        <input v-model="repoInput" type="text" class="text-input" placeholder="repo" aria-label="Repository" required />
        <button type="submit" class="primary-btn">Save</button>
        <button v-if="github.binding" type="button" class="text-btn danger" @click="onUnbind">Unbind</button>
      </form>
    </section>

    <section class="card">
      <div class="card-head">
        <h3>API usage</h3>
        <button
          v-if="github.loading && github.activeRequestId"
          type="button"
          class="text-btn danger"
          @click="github.cancelActiveRequest()"
        >
          Cancel request
        </button>
      </div>
      <dl v-if="github.rateLimit && github.rateLimit.remaining !== null" class="meta">
        <dt>Remaining</dt>
        <dd>{{ github.rateLimit.remaining }} / {{ github.rateLimit.limit ?? '?' }}</dd>
        <dt v-if="github.rateLimit.resetEpoch">Resets</dt>
        <dd v-if="github.rateLimit.resetEpoch">{{ resetTime(github.rateLimit.resetEpoch) }}</dd>
      </dl>
      <p v-else class="hint">Shown after the first GitHub request.</p>
      <p v-if="github.rateLimited" class="error">Rate limit reached; wait for the reset before refreshing.</p>
      <p v-else-if="github.error" class="error">{{ github.error }}</p>
    </section>
  </div>
</template>

<style scoped>
.conn {
  flex: 1;
  overflow-y: auto;
  padding: 16px 20px;
  display: flex;
  flex-direction: column;
  gap: 12px;
  max-width: 720px;
}

.card {
  padding: 12px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
  display: flex;
  flex-direction: column;
  gap: 8px;
}

.card-head {
  display: flex;
  align-items: center;
  gap: 8px;
}

.card-head h3 {
  flex: 1;
  margin: 0;
  font-size: 13.5px;
  font-weight: 600;
}

.pill {
  font-size: 11px;
  padding: 2px 8px;
  border-radius: 999px;
}

.pill.ok {
  color: var(--status-completed);
  background: color-mix(in srgb, var(--status-completed) 14%, transparent);
}

.pill.warn {
  color: var(--status-awaiting);
  background: color-mix(in srgb, var(--status-awaiting) 14%, transparent);
}

.meta {
  display: grid;
  grid-template-columns: max-content 1fr;
  gap: 5px 14px;
  margin: 0;
  font-size: 12px;
}

.meta dt {
  color: var(--text-muted);
}

.meta dd {
  margin: 0;
}

.repo {
  display: flex;
  align-items: baseline;
  gap: 10px;
}

.mono {
  font-family: var(--font-mono);
  font-size: 12px;
}

.muted,
.hint {
  margin: 0;
  font-size: 12px;
  color: var(--text-muted);
}

.error {
  margin: 0;
  font-size: 12px;
  color: var(--status-failed);
}

.bind-form {
  display: flex;
  align-items: center;
  gap: 6px;
}

.slash {
  color: var(--text-muted);
}

.text-input {
  flex: 1;
  min-width: 0;
  padding: 5px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-input);
  color: var(--text-primary);
  font: inherit;
  font-size: 12px;
}

.primary-btn {
  padding: 5px 12px;
  border: none;
  border-radius: 6px;
  background: var(--brand-accent);
  color: var(--on-brand);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.text-btn {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}

.text-btn:hover {
  color: var(--text-primary);
}

.text-btn.danger {
  color: var(--status-failed);
}

.icon-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  padding: 0;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.icon-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}
</style>
