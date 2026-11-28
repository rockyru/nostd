<script setup lang="ts">
import { computed, nextTick, ref, shallowRef, watch } from 'vue';
import type { ProviderDescriptor, RepoReviewPolicy, TaskDetail, WorkflowMode } from '../../../ipc/types';
import { formatIpcError, projectConfigLoad, setTaskWorkflowMode, taskForSession } from '../../../ipc/client';
import { isActiveRunState } from '../../../utils/tasks';
import { WORKFLOW_MODES, WORKFLOW_MODE_HINT, WORKFLOW_MODE_LABEL, isWorkflowMode } from '../../../utils/workflow';
import { activeConfirm } from '../../../utils/confirm';
import ProviderIcon from '../../../components/ProviderIcon.vue';
import { useAgentsStore } from '../../../stores/agents';
import { useReviewStore } from '../../../stores/review';
import { useWorkspaceStore } from '../../../stores/workspace';
import { useTasksStore } from '../../../stores/tasks';
import {
  activeExecutionStrategyLabel,
  describeProviderStrategySupport,
  EXECUTION_STRATEGIES,
  normalizeAgentWorkflowConfig,
  workflowPreset,
  type CanonicalExecutionStrategyId,
} from '../../../utils/agentWorkflow';
import { isAutoFixEligible, MAX_AUTO_FIX_ROUNDS } from '../../../utils/codeReview';
import {
  effortOptionsFor,
  executionChanges,
  hasExecutionChanges,
  nextWorkflowConfig,
  selectedStrategyId,
  type ExecutionDraft,
} from '../../../utils/composerControls';
import { useAccountProfiles } from './useAccountProfiles';

const props = defineProps<{
  provider?: ProviderDescriptor;
  /** Reasoning efforts the picked Codex model supports. */
  codexEffortOptions?: string[];
}>();

const emit = defineEmits<{ (e: 'open-terminal'): void }>();

const agents = useAgentsStore();
const review = useReviewStore();
const workspace = useWorkspaceStore();
const tasks = useTasksStore();

const providerId = computed(() => props.provider?.provider ?? null);
const accounts = useAccountProfiles(providerId);

const open = ref(false);
const triggerRef = ref<HTMLButtonElement | null>(null);
const panelRef = ref<HTMLElement | null>(null);
const accountsOpen = ref(false);
const newAccountLabel = ref('');
const applying = ref(false);
const policy = ref<RepoReviewPolicy | null>(null);

const wf = computed(() => normalizeAgentWorkflowConfig(workspace.settings.agentWorkflow));
const strategyLabel = computed(() => activeExecutionStrategyLabel(wf.value));

const isSubscription = computed(() => props.provider?.billingMode === 'subscription');
const isClaude = computed(() => providerId.value === 'claude-terminal');
const isCodex = computed(() => providerId.value === 'codex');
const offersAutoFix = computed(() => isAutoFixEligible(props.provider?.billingMode));

function currentEffort(): string | null {
  if (isClaude.value) return agents.claudeEffort;
  if (isCodex.value && (props.codexEffortOptions?.length ?? 0) > 0) return agents.codexEffort;
  return null;
}

/** What is in effect now, in the dialog's terms. */
function snapshot(): ExecutionDraft {
  return {
    profileId: isSubscription.value ? accounts.targetId.value : null,
    strategy: selectedStrategyId(wf.value),
    effort: currentEffort(),
    subagentHints: isClaude.value ? wf.value.claudeSubagentHints : null,
    autoFix: offersAutoFix.value ? review.autoFixApi : null,
    autoFixRounds: offersAutoFix.value ? review.autoFixRounds : null,
  };
}

const draft = ref<ExecutionDraft>(snapshot());
const baseline = ref<ExecutionDraft>(snapshot());

/** The workflow config Apply would save (to preview its effects). */
const draftWorkflow = computed(() => nextWorkflowConfig(wf.value, draft.value) ?? wf.value);

const effortOptions = computed(() =>
  effortOptionsFor(
    providerId.value,
    props.codexEffortOptions,
    draftWorkflow.value.enabled && draftWorkflow.value.adaptiveEffort,
  ),
);

const changes = computed(() => executionChanges(baseline.value, draft.value, wf.value));
const dirty = computed(() => hasExecutionChanges(changes.value));

const draftAccountLabel = computed(
  () => accounts.profiles.value.find((p) => p.id === draft.value.profileId)?.label ?? 'Default',
);

/** Changes besides the account pick, which Sign in / Add would throw away. */
const otherChangesPending = computed(() => {
  const rest = { ...changes.value };
  delete rest.profileId;
  return hasExecutionChanges(rest);
});

const showSubagentHints = computed(() => isClaude.value && draft.value.strategy !== 'manual');
const showWorkflow = computed(() => showSubagentHints.value || offersAutoFix.value || policy.value !== null);

const capabilityNote = computed(() => describeProviderStrategySupport(providerId.value));

const triggerTitle = computed(() => {
  const parts = [`Execution settings: ${strategyLabel.value}`];
  if (isSubscription.value) parts.push(`account ${accounts.currentLabel.value}`);
  const effort = currentEffort();
  if (effort && effort !== 'default') parts.push(`effort ${effort}`);
  return parts.join(' · ');
});

function strategyCopy(id: CanonicalExecutionStrategyId): { label: string; description: string } {
  const opt = EXECUTION_STRATEGIES.find((s) => s.id === id);
  return { label: opt?.shortLabel ?? id, description: opt?.description ?? '' };
}

function pickStrategy(id: CanonicalExecutionStrategyId): void {
  draft.value = {
    ...draft.value,
    strategy: id,
    // The toggle shows what the picked preset does.
    subagentHints: isClaude.value ? workflowPreset(id).claudeSubagentHints : null,
  };
}

async function loadPolicy(): Promise<void> {
  try {
    policy.value = (await projectConfigLoad())?.reviewPolicy ?? null;
  } catch {
    policy.value = null;
  }
}

// Workflow mode (SC-06): shown only when this session is linked to a task
// (a task run with this session id). Applies to the task's next run.
const linkedTask = shallowRef<TaskDetail | null>(null);
const modeDraft = ref<WorkflowMode>('direct');
const modeError = ref<string | null>(null);
const linkedMode = computed<WorkflowMode>(() =>
  isWorkflowMode(linkedTask.value?.workflowMode) ? linkedTask.value.workflowMode : 'direct',
);
const modeDirty = computed(() => linkedTask.value !== null && modeDraft.value !== linkedMode.value);
const linkedHasActiveRun = computed(
  () => linkedTask.value?.runs.some((r) => isActiveRunState(r.state)) ?? false,
);

async function loadLinkedTask(): Promise<void> {
  linkedTask.value = null;
  modeError.value = null;
  const sid = agents.activeSessionId;
  if (!sid) return;
  try {
    const t = await taskForSession(sid);
    if (agents.activeSessionId !== sid) return;
    linkedTask.value = t ?? null;
    modeDraft.value = isWorkflowMode(t?.workflowMode) ? t.workflowMode : 'direct';
  } catch {
    linkedTask.value = null;
  }
}

function openDialog(): void {
  void loadLinkedTask();
  baseline.value = snapshot();
  draft.value = snapshot();
  accountsOpen.value = false;
  newAccountLabel.value = '';
  accounts.load();
  void loadPolicy();
  open.value = true;
  void nextTick(() => panelRef.value?.focus());
}

function closeDialog(): void {
  open.value = false;
  void nextTick(() => triggerRef.value?.focus());
}

async function apply(): Promise<void> {
  const c = changes.value;
  applying.value = true;
  try {
    const t = linkedTask.value;
    if (t && modeDirty.value) {
      try {
        const next = await setTaskWorkflowMode(t.workspaceId, t.id, modeDraft.value, t.revision);
        linkedTask.value = next;
        // Keep the Tasks view in step (list summary and open detail).
        tasks.put(next);
      } catch (err) {
        // Keep the dialog open so the refusal (e.g. an active run) is read.
        modeError.value = formatIpcError(err);
        return;
      }
    }
    if (c.workflow) await workspace.updateSettings({ agentWorkflow: c.workflow });
    if (c.effort !== undefined) {
      if (isClaude.value) agents.claudeEffort = c.effort;
      else if (isCodex.value) agents.codexEffort = c.effort;
    }
    if (c.autoFix) review.setAutoFix(c.autoFix.enabled, c.autoFix.rounds);
    if (c.profileId) await accounts.choose(c.profileId);
  } finally {
    applying.value = false;
  }
  closeDialog();
}

/** "This chat" / "New chats" markers for an account row. */
function accountTags(id: string): string {
  const tags: string[] = [];
  if (accounts.chatId.value && accounts.currentId.value === id) tags.push('This chat');
  if (accounts.newChatId.value === id) tags.push('New chats');
  return tags.join(' · ');
}

function pickAccount(id: string): void {
  draft.value = { ...draft.value, profileId: id };
  accountsOpen.value = false;
}

async function addAccount(): Promise<void> {
  const label = newAccountLabel.value.trim();
  if (!label) return;
  newAccountLabel.value = '';
  if (await accounts.add(label)) {
    closeDialog();
    emit('open-terminal');
  }
}

async function removeAccount(id: string, label: string): Promise<void> {
  await accounts.remove(id, label);
  // Never apply an account that no longer exists.
  const exists = (pid: string | null) => accounts.profiles.value.some((p) => p.id === pid);
  if (!exists(baseline.value.profileId)) baseline.value = { ...baseline.value, profileId: accounts.targetId.value };
  if (!exists(draft.value.profileId)) draft.value = { ...draft.value, profileId: baseline.value.profileId };
}

function signIn(id: string, label: string): void {
  if (accounts.signIn(id, label)) {
    closeDialog();
    emit('open-terminal');
  }
}

function focusables(): HTMLElement[] {
  return Array.from(
    panelRef.value?.querySelectorAll<HTMLElement>(
      'button:not(:disabled), select:not(:disabled), input:not(:disabled), [tabindex]:not([tabindex="-1"])',
    ) ?? [],
  );
}

function onKeydown(ev: KeyboardEvent): void {
  // A confirmation (e.g. removing an account) sits above this dialog.
  if (activeConfirm.value) return;
  if (ev.key === 'Escape') {
    ev.preventDefault();
    ev.stopPropagation();
    if (accountsOpen.value) accountsOpen.value = false;
    else closeDialog();
    return;
  }
  if (ev.key === 'Tab') {
    // Keep focus inside the dialog.
    const list = focusables();
    if (list.length === 0) return;
    const first = list[0];
    const last = list[list.length - 1];
    if (ev.shiftKey && (document.activeElement === first || document.activeElement === panelRef.value)) {
      ev.preventDefault();
      last.focus();
    } else if (!ev.shiftKey && document.activeElement === last) {
      ev.preventDefault();
      first.focus();
    }
  }
}

// A provider switch while open would mix two providers' settings.
watch(providerId, () => {
  if (open.value) closeDialog();
});


const STRATEGY_IDS: CanonicalExecutionStrategyId[] = ['performance', 'balanced', 'economy', 'precision', 'manual'];
</script>

<template>
  <button
    ref="triggerRef"
    type="button"
    class="cmp-chip cmp-exec-trigger"
    :class="{ manual: wf.profile === 'manual' || !wf.enabled }"
    aria-haspopup="dialog"
    :aria-expanded="open"
    :aria-label="`Execution settings: ${strategyLabel}`"
    :title="triggerTitle"
    data-testid="composer-execution-settings"
    @click="open ? closeDialog() : openDialog()"
  >
    <svg class="cmp-icon accent" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
      <g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
        <path d="M2 4h12M2 8h12M2 12h12" />
        <path d="M5.5 2.5v3M10.5 6.5v3M6.5 10.5v3" />
      </g>
    </svg>
    <span class="cmp-chip-label cmp-collapsible">{{ strategyLabel }}</span>
    <svg class="cmp-caret" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
      <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
    </svg>
  </button>

  <Teleport to="body">
    <div v-if="open" class="xs-backdrop" @mousedown.self="closeDialog">
      <section
        ref="panelRef"
        class="xs-panel"
        role="dialog"
        aria-modal="true"
        aria-labelledby="xs-title"
        tabindex="-1"
        @keydown="onKeydown"
      >
        <header class="xs-head">
          <svg class="xs-head-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
            <g fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round">
              <path d="M2 4h12M2 8h12M2 12h12" />
              <path d="M5.5 2.5v3M10.5 6.5v3M6.5 10.5v3" />
            </g>
          </svg>
          <h2 id="xs-title" class="xs-title">Execution settings</h2>
          <button type="button" class="xs-close" aria-label="Close execution settings" @click="closeDialog">×</button>
        </header>

        <div class="xs-body">
          <section v-if="isSubscription && provider" class="xs-section" aria-labelledby="xs-sub">
            <h3 id="xs-sub" class="xs-label">Subscription</h3>
            <button
              type="button"
              class="xs-select"
              :aria-expanded="accountsOpen"
              :aria-controls="accountsOpen ? 'xs-accounts' : undefined"
              data-testid="execution-account"
              @click="accountsOpen = !accountsOpen"
            >
              <ProviderIcon :provider="provider.provider" :size="15" />
              <span class="xs-select-main">{{ provider.displayName }}</span>
              <span class="xs-pill">{{ draftAccountLabel }}</span>
              <svg class="cmp-caret xs-select-caret" viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
                <path d="M4 6l4 4 4-4" fill="none" stroke="currentColor" stroke-width="1.75" stroke-linecap="round" stroke-linejoin="round" />
              </svg>
            </button>
            <div v-if="accountsOpen" id="xs-accounts" class="xs-accounts">
              <div v-for="prof in accounts.profiles.value" :key="prof.id" class="xs-account-row">
                <button
                  type="button"
                  class="xs-account"
                  :class="{ active: draft.profileId === prof.id }"
                  :aria-pressed="draft.profileId === prof.id"
                  @click="pickAccount(prof.id)"
                >
                  <span class="xs-account-name">
                    <span>{{ prof.label }}</span>
                    <span
                      v-if="prof.signedIn !== undefined && prof.signedIn !== null"
                      class="xs-login"
                      :class="{ out: !prof.signedIn }"
                      :data-testid="`account-login-${prof.id}`"
                    >
                      {{ prof.signedIn ? 'Signed in' : 'Not signed in' }}
                    </span>
                  </span>
                  <span class="xs-muted">{{ accountTags(prof.id) }}</span>
                </button>
                <button
                  v-if="!prof.isDefault"
                  type="button"
                  class="xs-mini"
                  :class="{ quiet: prof.signedIn === true, prominent: prof.signedIn === false }"
                  :disabled="otherChangesPending"
                  :title="
                    otherChangesPending
                      ? 'Apply or cancel your changes first'
                      : prof.signedIn
                        ? 'Already signed in. Sign in again if the login expired or to switch accounts.'
                        : 'Open a terminal to sign in to this account'
                  "
                  @click="signIn(prof.id, prof.label)"
                >
                  {{ prof.signedIn ? 'Re-sign in' : 'Sign in' }}
                </button>
                <button
                  v-if="!prof.isDefault"
                  type="button"
                  class="xs-mini danger"
                  :aria-label="`Remove account ${prof.label}`"
                  title="Remove account profile"
                  @click="removeAccount(prof.id, prof.label)"
                >
                  ×
                </button>
              </div>
              <form class="xs-add" @submit.prevent="addAccount">
                <input
                  v-model="newAccountLabel"
                  type="text"
                  class="xs-input"
                  placeholder="Add account (e.g. Work Pro)..."
                  aria-label="New account name"
                />
                <button
                  type="submit"
                  class="xs-btn"
                  :disabled="!newAccountLabel.trim() || otherChangesPending"
                  :title="otherChangesPending ? 'Apply or cancel your changes first' : 'Add the account and sign in to it'"
                >
                  Add
                </button>
              </form>
            </div>
            <p class="xs-hint" data-testid="execution-account-hint">{{ accounts.hint.value }}</p>
          </section>

          <section class="xs-section" aria-labelledby="xs-strategy">
            <h3 id="xs-strategy" class="xs-label">Execution strategy</h3>
            <div class="xs-cards" role="radiogroup" aria-labelledby="xs-strategy">
              <button
                v-for="id in STRATEGY_IDS"
                :key="id"
                type="button"
                role="radio"
                class="xs-card"
                :class="{ selected: draft.strategy === id, manual: id === 'manual' }"
                :aria-checked="draft.strategy === id"
                @click="pickStrategy(id)"
              >
                <svg class="xs-card-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                  <g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                    <path v-if="id === 'performance'" d="M9 1.5 3.5 9H8l-1 5.5L12.5 7H8L9 1.5Z" />
                    <template v-else-if="id === 'balanced'">
                      <path d="M2 4h12M2 8h12M2 12h12" />
                      <path d="M5.5 2.5v3M10.5 6.5v3M6.5 10.5v3" />
                    </template>
                    <template v-else-if="id === 'economy'">
                      <path d="M3 13c0-6 4-9.5 10-10 0 6-3.5 10-10 10Z" />
                      <path d="M3 13 9 7" />
                    </template>
                    <template v-else-if="id === 'precision'">
                      <circle cx="8" cy="8" r="5" />
                      <circle cx="8" cy="8" r="1.5" />
                      <path d="M8 1v2M8 13v2M1 8h2M13 8h2" />
                    </template>
                    <template v-else>
                      <path d="M4 8V4.5a1 1 0 0 1 2 0V8M6 7V3.5a1 1 0 0 1 2 0V7M8 7V4a1 1 0 0 1 2 0v4M10 8V6a1 1 0 0 1 2 0v3.5A4.5 4.5 0 0 1 7.5 14 4 4 0 0 1 4 11.8L2.6 9.4a1 1 0 0 1 1.7-1Z" />
                    </template>
                  </g>
                </svg>
                <span class="xs-card-copy">
                  <span class="xs-card-title">{{ strategyCopy(id).label }}</span>
                  <span class="xs-card-desc">{{ strategyCopy(id).description }}</span>
                </span>
              </button>
            </div>
            <p v-if="draft.strategy === 'custom'" class="xs-hint" data-testid="execution-custom-note">
              Custom settings from Settings → AI workflow are in use. Pick a strategy to replace them.
            </p>
            <p class="xs-hint">{{ capabilityNote }}</p>
          </section>

          <section v-if="effortOptions.length > 0" class="xs-section" aria-labelledby="xs-effort">
            <h3 id="xs-effort" class="xs-label">Reasoning effort</h3>
            <select
              class="xs-native-select"
              aria-labelledby="xs-effort"
              data-testid="execution-effort"
              :value="draft.effort ?? 'default'"
              @change="draft = { ...draft, effort: ($event.target as HTMLSelectElement).value }"
            >
              <option v-for="opt in effortOptions" :key="opt.value" :value="opt.value">{{ opt.label }}</option>
            </select>
          </section>

          <section
            v-if="linkedTask"
            class="xs-section"
            aria-labelledby="xs-mode"
            data-testid="execution-workflow-mode"
          >
            <h3 id="xs-mode" class="xs-label">Workflow mode · {{ linkedTask.stableKey }}</h3>
            <select
              class="xs-native-select"
              aria-labelledby="xs-mode"
              data-testid="execution-workflow-mode-select"
              :value="modeDraft"
              :disabled="linkedHasActiveRun"
              @change="modeDraft = ($event.target as HTMLSelectElement).value as WorkflowMode"
            >
              <option v-for="m in WORKFLOW_MODES" :key="m" :value="m">{{ WORKFLOW_MODE_LABEL[m] }}</option>
            </select>
            <p class="xs-hint">{{ WORKFLOW_MODE_HINT[modeDraft] }}</p>
            <p class="xs-hint" data-testid="execution-workflow-mode-note">
              <template v-if="linkedHasActiveRun">
                The task has an active run, so its mode cannot change now. A running session is never altered.
              </template>
              <template v-else>Changes apply to the task's next run, not the current one.</template>
            </p>
            <p v-if="modeError" class="xs-hint" role="alert">{{ modeError }}</p>
          </section>

          <section v-if="showWorkflow" class="xs-section" aria-labelledby="xs-workflow">
            <h3 id="xs-workflow" class="xs-label">Workflow</h3>
            <ul class="xs-rows">
              <li v-if="showSubagentHints" class="xs-row">
                <svg class="xs-row-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                  <g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round">
                    <circle cx="8" cy="3.5" r="2" />
                    <circle cx="3.5" cy="12.5" r="2" />
                    <circle cx="12.5" cy="12.5" r="2" />
                    <path d="M7 5.3 4.5 10.7M9 5.3l2.5 5.4" />
                  </g>
                </svg>
                <span class="xs-row-copy">
                  <span id="xs-subagents" class="xs-row-title">Suggest subagents</span>
                  <span class="xs-row-desc">
                    Tells Claude Code to hand exploration to subagents. It can still use them when this is off.
                  </span>
                </span>
                <button
                  type="button"
                  role="switch"
                  class="xs-switch"
                  :aria-checked="Boolean(draft.subagentHints)"
                  aria-labelledby="xs-subagents"
                  @click="draft = { ...draft, subagentHints: !draft.subagentHints }"
                >
                  <span class="xs-switch-knob" />
                </button>
              </li>
              <li v-if="offersAutoFix" class="xs-row">
                <svg class="xs-row-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                  <path
                    d="M8 1.8 3 3.6v4c0 3.1 2.1 5.4 5 6.6 2.9-1.2 5-3.5 5-6.6v-4L8 1.8Z"
                    fill="none"
                    stroke="currentColor"
                    stroke-width="1.4"
                    stroke-linejoin="round"
                  />
                </svg>
                <span class="xs-row-copy">
                  <span id="xs-autofix" class="xs-row-title">Auto-fix and re-review</span>
                  <span class="xs-row-desc">
                    When an API-billed review requests changes, send the fixes and review again, up to
                    <select
                      class="xs-inline-select"
                      aria-label="Auto-fix rounds"
                      :value="draft.autoFixRounds ?? 2"
                      :disabled="!draft.autoFix"
                      @change="draft = { ...draft, autoFixRounds: Number(($event.target as HTMLSelectElement).value) }"
                    >
                      <option v-for="n in MAX_AUTO_FIX_ROUNDS" :key="n" :value="n">{{ n }}</option>
                    </select>
                    rounds.
                  </span>
                </span>
                <button
                  type="button"
                  role="switch"
                  class="xs-switch"
                  :aria-checked="Boolean(draft.autoFix)"
                  aria-labelledby="xs-autofix"
                  @click="draft = { ...draft, autoFix: !draft.autoFix }"
                >
                  <span class="xs-switch-knob" />
                </button>
              </li>
              <li v-if="policy" class="xs-row" data-testid="execution-review-policy">
                <svg class="xs-row-icon" viewBox="0 0 16 16" width="16" height="16" aria-hidden="true">
                  <g fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round">
                    <path d="M4 1.5h5.5L12.5 4.5v10h-8.5z" />
                    <path d="M6.5 8h4M6.5 10.5h4" />
                  </g>
                </svg>
                <span class="xs-row-copy">
                  <span class="xs-row-title">Repository review policy</span>
                  <span class="xs-row-desc">
                    <template v-if="policy.minSeverity">{{ policy.minSeverity }} and above</template>
                    <template v-else>All severities</template>
                    <template v-if="policy.exclude.length">
                      · {{ policy.exclude.length }} excluded path{{ policy.exclude.length === 1 ? '' : 's' }}</template>
                    <template v-if="policy.requireHumanApproval"> · human approval required</template>
                    · set in nostd.yaml
                  </span>
                </span>
              </li>
            </ul>
          </section>
        </div>

        <footer class="xs-foot">
          <button type="button" class="xs-btn" @click="closeDialog">Cancel</button>
          <button
            type="button"
            class="xs-btn primary"
            :disabled="!(dirty || modeDirty) || applying"
            data-testid="execution-apply"
            @click="apply"
          >
            Apply settings
          </button>
        </footer>
      </section>
    </div>
  </Teleport>
</template>

<style scoped>
.cmp-exec-trigger.manual .cmp-icon {
  color: var(--text-muted);
}

/* Below ConfirmDialog (200) so removing an account can ask first. */
.xs-backdrop {
  position: fixed;
  inset: 0;
  z-index: 150;
  display: flex;
  align-items: center;
  justify-content: center;
  padding: 24px;
  background: rgba(0, 0, 0, 0.55);
}

.xs-panel {
  display: flex;
  flex-direction: column;
  width: min(640px, 100%);
  max-height: 100%;
  border: 1px solid var(--border-strong);
  border-radius: 10px;
  background: var(--bg-surface);
  box-shadow: 0 20px 48px rgba(0, 0, 0, 0.45);
  color: var(--text-primary);
  outline: none;
  overflow: hidden;
}

.xs-head {
  display: flex;
  align-items: center;
  gap: 9px;
  padding: 14px 18px;
  border-bottom: 1px solid var(--border-subtle);
}

.xs-head-icon {
  flex: none;
  color: var(--accent);
}

.xs-title {
  flex: 1;
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}

.xs-close {
  padding: 0 6px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  font-size: 18px;
  line-height: 1;
  cursor: pointer;
}

.xs-close:hover {
  color: var(--text-primary);
  background: var(--bg-hover);
}

.xs-body {
  display: flex;
  flex-direction: column;
  overflow-y: auto;
}

.xs-section {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 14px 18px;
  border-bottom: 1px solid var(--border-subtle);
}

.xs-section:last-child {
  border-bottom: none;
}

.xs-label {
  margin: 0;
  font-size: 10.5px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  color: var(--text-muted);
}

.xs-hint {
  margin: 0;
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--text-muted);
}

.xs-muted {
  font-size: 10.5px;
  color: var(--text-muted);
}

.xs-select,
.xs-native-select {
  display: flex;
  align-items: center;
  gap: 8px;
  width: 100%;
  height: 36px;
  padding: 0 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-family: var(--font-sans);
  font-size: 12.5px;
  text-align: left;
  cursor: pointer;
  box-sizing: border-box;
}

.xs-select:hover,
.xs-native-select:hover,
.xs-select[aria-expanded='true'] {
  border-color: var(--border-strong);
}

.xs-select:focus-visible,
.xs-native-select:focus-visible,
.xs-card:focus-visible,
.xs-switch:focus-visible,
.xs-btn:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 1px;
}

.xs-select-main {
  font-weight: 600;
}

.xs-pill {
  padding: 1px 7px;
  border: 1px solid var(--border-strong);
  border-radius: 5px;
  background: var(--bg-surface);
  color: var(--text-secondary);
  font-size: 11.5px;
}

.xs-select-caret {
  margin-left: auto;
}

.xs-accounts {
  display: flex;
  flex-direction: column;
  gap: 2px;
  padding: 5px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
}

.xs-account-row {
  display: flex;
  align-items: center;
  gap: 4px;
}

.xs-account {
  display: flex;
  flex: 1;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  min-width: 0;
  padding: 6px 8px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 12px;
  text-align: left;
  cursor: pointer;
}

.xs-account:hover,
.xs-account.active {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.xs-account.active {
  font-weight: 500;
}

.xs-mini {
  padding: 3px 7px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  background: transparent;
  color: var(--text-secondary);
  font-size: 10.5px;
  white-space: nowrap;
  cursor: pointer;
}

.xs-account-name {
  display: inline-flex;
  align-items: baseline;
  gap: 8px;
  min-width: 0;
}

.xs-login {
  font-size: 10.5px;
  color: var(--text-muted);
}

.xs-login.out {
  color: var(--warn);
}

.xs-mini.quiet {
  border-color: transparent;
  color: var(--text-muted);
}

.xs-mini.prominent {
  border-color: var(--border-strong);
  color: var(--text-primary);
  font-weight: 600;
}

.xs-mini:disabled {
  opacity: 0.5;
  cursor: default;
}

.xs-mini:hover:not(:disabled) {
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.xs-mini.danger:hover:not(:disabled) {
  border-color: var(--danger);
  color: var(--danger);
}

.xs-add {
  display: flex;
  gap: 6px;
  padding-top: 5px;
  border-top: 1px solid var(--border-subtle);
}

.xs-input {
  flex: 1;
  min-width: 0;
  padding: 5px 8px;
  border: 1px solid var(--border-subtle);
  border-radius: 5px;
  outline: none;
  background: var(--bg-surface);
  color: var(--text-primary);
  font-size: 12px;
}

.xs-input::placeholder {
  color: var(--text-muted);
  opacity: 1;
}

.xs-input:focus {
  border-color: var(--border-strong);
}

.xs-cards {
  display: grid;
  grid-template-columns: repeat(auto-fill, minmax(140px, 1fr));
  gap: 8px;
}

.xs-card {
  display: flex;
  align-items: flex-start;
  gap: 9px;
  padding: 10px;
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  text-align: left;
  cursor: pointer;
  transition: border-color 120ms ease, background-color 120ms ease;
}

.xs-card:hover {
  border-color: var(--border-strong);
}

/* Manual opts out of the presets: a slim full-width row under them. */
.xs-card.manual {
  grid-column: 1 / -1;
  align-items: center;
  padding: 8px 10px;
}

.xs-card.manual .xs-card-icon {
  margin-top: 0;
}

.xs-card.manual .xs-card-copy {
  flex-direction: row;
  flex-wrap: wrap;
  align-items: baseline;
  gap: 2px 8px;
}

.xs-card.selected {
  border-color: var(--accent);
  background: var(--accent-muted);
}

.xs-card-icon {
  flex: none;
  margin-top: 1px;
  color: var(--text-secondary);
}

.xs-card.selected .xs-card-icon {
  color: var(--accent);
}

.xs-card-copy {
  display: flex;
  flex-direction: column;
  gap: 3px;
  min-width: 0;
}

.xs-card-title {
  font-size: 12.5px;
  font-weight: 600;
}

.xs-card-desc {
  font-size: 11px;
  line-height: 1.4;
  color: var(--text-secondary);
}

.xs-rows {
  display: flex;
  flex-direction: column;
  margin: 0;
  padding: 0;
  list-style: none;
}

.xs-row {
  display: flex;
  align-items: center;
  gap: 12px;
  padding: 10px 0;
  border-bottom: 1px solid var(--border-subtle);
}

.xs-row:first-child {
  padding-top: 2px;
}

.xs-row:last-child {
  padding-bottom: 2px;
  border-bottom: none;
}

.xs-row-icon {
  flex: none;
  color: var(--text-secondary);
}

.xs-row-copy {
  display: flex;
  flex: 1;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.xs-row-title {
  font-size: 12.5px;
  font-weight: 500;
}

.xs-row-desc {
  font-size: 11.5px;
  line-height: 1.45;
  color: var(--text-muted);
}

.xs-inline-select {
  padding: 0 2px;
  border: 1px solid var(--border-subtle);
  border-radius: 4px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 11px;
}

.xs-switch {
  position: relative;
  flex: none;
  width: 34px;
  height: 20px;
  padding: 0;
  border: 1px solid var(--border-strong);
  border-radius: 999px;
  background: var(--bg-elevated);
  cursor: pointer;
  transition: background-color 120ms ease, border-color 120ms ease;
}

.xs-switch[aria-checked='true'] {
  border-color: var(--brand-accent);
  background: var(--brand-accent);
}

.xs-switch-knob {
  position: absolute;
  top: 2px;
  left: 2px;
  width: 14px;
  height: 14px;
  border-radius: 50%;
  background: var(--text-secondary);
  transition: transform 120ms ease, background-color 120ms ease;
}

.xs-switch[aria-checked='true'] .xs-switch-knob {
  transform: translateX(14px);
  background: var(--on-brand);
}

.xs-foot {
  display: flex;
  justify-content: flex-end;
  gap: 8px;
  padding: 12px 18px;
  border-top: 1px solid var(--border-subtle);
}

.xs-btn {
  height: 30px;
  padding: 0 14px;
  border: 1px solid var(--border-strong);
  border-radius: 6px;
  background: var(--bg-elevated);
  color: var(--text-primary);
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.xs-btn:hover:not(:disabled) {
  background: var(--bg-hover);
}

.xs-btn:disabled {
  opacity: 0.5;
  cursor: default;
}

.xs-btn.primary {
  border-color: transparent;
  background: var(--brand-accent);
  color: var(--on-brand);
  font-weight: 600;
}

.xs-btn.primary:hover:not(:disabled) {
  background: var(--brand-accent);
  filter: brightness(1.05);
}

@media (prefers-reduced-motion: reduce) {
  .xs-switch,
  .xs-switch-knob,
  .xs-card {
    transition: none;
  }
}
</style>
