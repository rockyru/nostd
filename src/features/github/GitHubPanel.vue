<script setup lang="ts">
import { onMounted, ref, watch } from 'vue';
import { useGitHubStore } from '../../stores/github';
import { useWorkspaceStore } from '../../stores/workspace';
import { requestConfirm } from '../../utils/confirm';

const github = useGitHubStore();
const workspace = useWorkspaceStore();

const showBindForm = ref(false);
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

onMounted(() => {
  if (!github.authStatus) {
    void github.refreshAuthStatus();
  }
  if (workspace.workspaceId && !github.binding) {
    void github.loadWorkspaceBinding();
  }
});

async function onSubmitBinding(): Promise<void> {
  const ok = await github.bindRepository(ownerInput.value, repoInput.value);
  if (ok) {
    showBindForm.value = false;
    github.openDashboard();
  }
}

async function onOpenPulls(): Promise<void> {
  github.openDashboard('pulls');
  if (github.pulls.length === 0) {
    await github.refreshAll();
  }
}

async function onOpenActions(): Promise<void> {
  github.openDashboard('actions');
  if (github.runs.length === 0) {
    await github.refreshAll();
  }
}

async function onOpenDeployments(): Promise<void> {
  github.openDashboard('deployments');
  if (github.workflows.length === 0 && github.deploymentHistory.length === 0) {
    await github.refreshAll();
  }
}
</script>

<template>
  <aside class="panel">
    <div class="panel-header">
      <span>GITHUB (READ-ONLY)</span>
      <button type="button" class="mini-btn" @click="github.refreshAuthStatus()">
        Auth
      </button>
    </div>

    <div class="scroll-body">
      <div class="card">
        <div class="card-top">
          <span class="badge" :class="github.authStatus?.authenticated ? 'ok' : 'warn'">
            {{ github.authStatus?.authenticated ? 'AUTHENTICATED' : 'AUTH NEEDED' }}
          </span>
          <span v-if="github.authStatus?.username" class="mono-muted">
            @{{ github.authStatus.username }}
          </span>
        </div>
        <p v-if="!github.authStatus?.authenticated" class="hint">
          Run <code>gh auth login</code> in your terminal to inspect private repositories, PRs, and workflow logs.
        </p>
      </div>

      <div class="card">
        <div class="card-top">
          <strong>Repository Binding</strong>
          <button type="button" class="mini-btn" @click="showBindForm = !showBindForm">
            {{ showBindForm ? 'Cancel' : github.binding ? 'Change' : 'Bind' }}
          </button>
        </div>

        <div v-if="github.repoSlug" class="repo-slug">
          <span class="mono">{{ github.repoSlug }}</span>
          <span class="badge">{{ github.binding?.source }}</span>
        </div>
        <p v-else class="hint">
          No GitHub repository bound to this workspace.
        </p>

        <form v-if="showBindForm" class="bind-form" @submit.prevent="onSubmitBinding">
          <input
            v-model="ownerInput"
            type="text"
            class="text-input"
            placeholder="owner (e.g. rockyru)"
            required
          />
          <input
            v-model="repoInput"
            type="text"
            class="text-input"
            placeholder="repo (e.g. nostd-dev)"
            required
          />
          <div class="row-actions">
            <button type="submit" class="primary-btn">Save Binding</button>
            <button
              v-if="github.binding"
              type="button"
              class="mini-btn"
              @click="
                requestConfirm({
                  title: 'Unbind repository',
                  message: `Remove GitHub repository binding for ${github.repoSlug}?`,
                  confirmLabel: 'Unbind',
                  danger: true,
                }).then((ok) => {
                  if (ok) void github.clearBinding();
                })
              "
            >
              Unbind
            </button>
          </div>
        </form>
      </div>

      <div v-if="github.repoSlug" class="nav-cards">
        <button type="button" class="nav-btn" @click="onOpenPulls">
          <span>Pull Requests</span>
          <span class="mono-muted">{{ github.pulls.length || 'Open' }}</span>
        </button>
        <button type="button" class="nav-btn" @click="onOpenActions">
          <span>Actions &amp; Logs</span>
          <span class="mono-muted">{{ github.runs.length || 'Open' }}</span>
        </button>
        <button type="button" class="nav-btn" @click="onOpenDeployments">
          <span>CI/CD &amp; Deploys</span>
          <span class="mono-muted">{{ github.deploymentHistory.length || 'Open' }}</span>
        </button>
        <button
          v-if="github.loading && github.activeRequestId"
          type="button"
          class="mini-btn danger-btn"
          @click="github.cancelActiveRequest()"
        >
          Cancel Active Request
        </button>
      </div>

      <div v-if="github.rateLimit?.remaining !== null && github.rateLimit" class="rate-note">
        Rate limit: {{ github.rateLimit.remaining }} / {{ github.rateLimit.limit ?? '?' }}
      </div>

      <div v-if="github.error" class="error-box">
        {{ github.error }}
      </div>
    </div>
  </aside>
</template>

<style scoped>
.panel {
  width: 260px;
  min-width: 230px;
  display: flex;
  flex-direction: column;
  border-right: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.panel-header {
  height: 32px;
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 0 10px;
  font-size: 11px;
  letter-spacing: 0.08em;
  color: var(--text-muted);
  border-bottom: 1px solid var(--border-subtle);
}

.scroll-body {
  flex: 1;
  overflow-y: auto;
  padding: 10px;
  display: flex;
  flex-direction: column;
  gap: 10px;
}

.card {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  padding: 8px;
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.card-top {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  font-size: 12px;
}

.repo-slug {
  display: flex;
  flex-wrap: wrap;
  align-items: center;
  justify-content: space-between;
  gap: 6px;
  font-size: 12px;
  min-width: 0;
}

.repo-slug .mono {
  min-width: 0;
  overflow-wrap: anywhere;
}

.bind-form {
  display: flex;
  flex-direction: column;
  gap: 6px;
  margin-top: 4px;
}

.row-actions {
  display: flex;
  gap: 6px;
}

.text-input {
  width: 100%;
  box-sizing: border-box;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-canvas);
  color: var(--text-primary);
  padding: 5px 7px;
  font-size: 12px;
}

.mini-btn {
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: transparent;
  color: var(--text-secondary);
  padding: 2px 7px;
  font-size: 11px;
  cursor: pointer;
}

.primary-btn {
  flex: 1;
  border: 1px solid var(--accent);
  border-radius: 4px;
  background: var(--accent);
  color: var(--on-accent);
  padding: 5px 8px;
  font-size: 11px;
  font-weight: 600;
  cursor: pointer;
}

.danger-btn {
  border-color: var(--danger);
  color: var(--danger);
}

.nav-cards {
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.nav-btn {
  display: flex;
  align-items: center;
  justify-content: space-between;
  padding: 8px 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 12px;
  cursor: pointer;
}

.nav-btn:hover {
  background: var(--bg-hover);
}

.badge {
  font-size: 10px;
  font-family: var(--font-mono);
  padding: 2px 7px;
  border-radius: 999px;
  background: var(--bg-canvas);
  color: var(--text-muted);
  flex-shrink: 0;
}

.badge.ok {
  background: var(--accent-muted);
  color: var(--text-primary);
}

.badge.warn {
  background: rgba(245, 158, 11, 0.14);
  color: var(--warn);
}

.mono {
  font-family: var(--font-mono);
}

.mono-muted {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
}

.hint {
  margin: 0;
  font-size: 11px;
  color: var(--text-muted);
  line-height: 1.4;
}

.rate-note {
  font-size: 11px;
  color: var(--text-muted);
  font-family: var(--font-mono);
}

.error-box {
  border: 1px solid var(--danger);
  border-radius: 6px;
  padding: 8px;
  font-size: 11px;
  color: var(--danger);
  word-break: break-word;
}
</style>
