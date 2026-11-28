<script setup lang="ts">
import { computed } from 'vue';
import type { OrchestrationSnapshot } from '../../utils/orchestrationGraph';

const props = withDefaults(
  defineProps<{
    snapshot: OrchestrationSnapshot;
    /** Full-screen canvas: larger type, no expand controls. */
    expanded?: boolean;
  }>(),
  { expanded: false },
);

const emit = defineEmits<{ expand: [] }>();

const manual = computed(() => props.snapshot.orchestratorEyebrow === 'DIRECT SESSION');
const overlapping = computed(() => props.snapshot.ordering === 'overlapping');
const activity = computed(() => props.snapshot.currentActivity);
</script>

<template>
  <section
    class="orch"
    :class="{ 'is-expanded': expanded }"
    role="region"
    aria-label="Agent orchestration workflow"
  >
    <header class="orch-head">
      <span class="orch-heading">
        <svg class="orch-heading-icon" viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <circle cx="8" cy="3.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
          <circle cx="3.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
          <circle cx="12.5" cy="12.5" r="1.6" fill="none" stroke="currentColor" stroke-width="1.3" />
          <path d="M8 5.1v3M3.5 10.9V8.6h9v2.3" fill="none" stroke="currentColor" stroke-width="1.3" />
        </svg>
        Execution workflow
      </span>
      <button
        v-if="!expanded"
        type="button"
        class="orch-icon-btn"
        title="Open orchestration canvas"
        aria-label="Open orchestration canvas"
        @click="emit('expand')"
      >
        <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
          <path
            d="M9.5 2.5h4v4M13.5 2.5L9 7M6.5 13.5h-4v-4M2.5 13.5L7 9"
            fill="none"
            stroke="currentColor"
            stroke-width="1.4"
            stroke-linecap="round"
            stroke-linejoin="round"
          />
        </svg>
      </button>
    </header>

    <div class="orch-agent" :class="{ manual }">
      <div class="orch-agent-main">
        <span class="orch-agent-name">{{ snapshot.orchestratorTitle }}</span>
        <span class="orch-agent-sub">
          {{ manual ? 'Direct session' : 'Orchestrator' }} · {{ snapshot.strategyLabel }}
        </span>
      </div>
      <span class="orch-agent-mode">{{ snapshot.modeLabel }}</span>
    </div>

    <dl class="orch-stats">
      <div class="orch-stat">
        <dt>Stages</dt>
        <dd>{{ snapshot.completedCount }}/{{ snapshot.totalStages }}</dd>
      </div>
      <div class="orch-stat">
        <dt>Subagents</dt>
        <dd>{{ snapshot.subagentsCount }}</dd>
      </div>
      <div class="orch-stat">
        <dt>Elapsed</dt>
        <dd class="mono">{{ snapshot.executionTime }}</dd>
      </div>
    </dl>

    <ol class="orch-timeline" :class="{ overlapping }" aria-label="Workflow stages">
      <li
        v-for="stage in snapshot.stages"
        :key="stage.id"
        class="orch-step"
        :class="`is-${stage.status}`"
        :aria-current="stage.status === 'running' ? 'step' : undefined"
      >
        <span class="orch-step-icon" aria-hidden="true">
          <svg v-if="stage.status === 'completed'" viewBox="0 0 16 16" width="14" height="14">
            <circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.3" />
            <path d="M5.3 8.2l1.8 1.8 3.6-3.8" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" stroke-linejoin="round" />
          </svg>
          <svg v-else-if="stage.status === 'running'" viewBox="0 0 16 16" width="14" height="14">
            <path
              d="M8 1.5v2.5M8 12v2.5M1.5 8H4M12 8h2.5M3.4 3.4l1.8 1.8M10.8 10.8l1.8 1.8M3.4 12.6l1.8-1.8M10.8 5.2l1.8-1.8"
              fill="none"
              stroke="currentColor"
              stroke-width="1.4"
              stroke-linecap="round"
            />
          </svg>
          <svg v-else-if="stage.status === 'attention'" viewBox="0 0 16 16" width="14" height="14">
            <path d="M8 2.2l6 10.6H2z" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linejoin="round" />
            <path d="M8 6.5v3M8 11.2v.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
          </svg>
          <svg v-else-if="stage.status === 'failed'" viewBox="0 0 16 16" width="14" height="14">
            <circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.3" />
            <path d="M8 4.8v3.8M8 11v.1" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" />
          </svg>
          <svg v-else viewBox="0 0 16 16" width="14" height="14">
            <circle cx="8" cy="8" r="5.5" fill="currentColor" />
          </svg>
        </span>
        <div class="orch-step-body">
          <div class="orch-step-head">
            <span class="orch-step-title">{{ stage.title }}</span>
            <span class="orch-step-state">{{ stage.statusLabel }}</span>
          </div>
          <div class="orch-step-sub">{{ stage.subtitle }}</div>
          <div v-if="activity && activity.stage === stage.id" class="orch-activity">
            <code class="orch-activity-title" :title="activity.title">{{ activity.title }}</code>
            <span class="orch-activity-label">Current activity</span>
          </div>
        </div>
      </li>
    </ol>

    <div v-if="activity && !activity.stage" class="orch-activity standalone">
      <code class="orch-activity-title" :title="activity.title">{{ activity.title }}</code>
      <span class="orch-activity-label">Current activity</span>
    </div>

    <p v-if="overlapping" class="orch-note is-warn" data-testid="orch-overlapping">
      Several stages ran at the same time, so this is not the order the work happened in.
    </p>
    <p v-else-if="snapshot.skippedStages" class="orch-note" data-testid="orch-skipped">
      Some stages weren't observed this turn. Stages are listed in their usual order, not the
      order the work happened in.
    </p>

    <details class="orch-subagents" :open="expanded || undefined">
      <summary class="orch-row-btn">
        <svg viewBox="0 0 16 16" width="14" height="14" aria-hidden="true">
          <circle cx="5.5" cy="5.5" r="2.2" fill="none" stroke="currentColor" stroke-width="1.3" />
          <circle cx="11" cy="6" r="1.8" fill="none" stroke="currentColor" stroke-width="1.3" />
          <path d="M1.8 13c.4-2.2 1.9-3.4 3.7-3.4s3.3 1.2 3.7 3.4M9.6 9.8c1.9-.3 3.5.7 4 3.2" fill="none" stroke="currentColor" stroke-width="1.3" stroke-linecap="round" />
        </svg>
        <span class="orch-row-label">Delegated subagents</span>
        <span class="orch-row-count">{{ snapshot.subagentsCount }}</span>
        <svg class="orch-chevron" viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
          <path d="M6 4l4 4-4 4" fill="none" stroke="currentColor" stroke-width="1.5" stroke-linecap="round" stroke-linejoin="round" />
        </svg>
      </summary>
      <ul v-if="snapshot.subagents.length" class="orch-sub-list">
        <li v-for="sub in snapshot.subagents" :key="sub.id" class="orch-sub-row" :class="`is-${sub.status}`">
          <span class="orch-dot" aria-hidden="true" />
          <span class="orch-sub-title" :title="sub.title">{{ sub.title }}</span>
          <span class="orch-sub-state">{{ sub.statusLabel }}</span>
        </li>
      </ul>
      <p v-else class="orch-empty">No subagents reported this turn.</p>
    </details>

    <button v-if="!expanded" type="button" class="orch-canvas-btn" @click="emit('expand')">
      <svg viewBox="0 0 16 16" width="13" height="13" aria-hidden="true">
        <path
          d="M9.5 2.5h4v4M13.5 2.5L9 7M6.5 13.5h-4v-4M2.5 13.5L7 9"
          fill="none"
          stroke="currentColor"
          stroke-width="1.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span>Open orchestration canvas</span>
    </button>

    <p class="orch-note">
      <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
        <circle cx="8" cy="8" r="6.3" fill="none" stroke="currentColor" stroke-width="1.3" />
        <path d="M8 7.3v3.6M8 5v.1" fill="none" stroke="currentColor" stroke-width="1.4" stroke-linecap="round" />
      </svg>
      <span>
        Research, Implementation and Validation are inferred from observed tool activity, not
        reported by the provider. Subagents count only delegations the provider reported.
      </span>
    </p>
  </section>
</template>

<style scoped>
.orch {
  display: flex;
  flex-direction: column;
  gap: 12px;
  font-size: 13px;
  color: var(--text-primary);
}

.orch-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.orch-heading {
  display: inline-flex;
  align-items: center;
  gap: 6px;
  font-size: 12px;
  font-weight: 500;
  color: var(--text-primary);
}

.orch-heading-icon {
  color: var(--accent);
}

.orch-icon-btn {
  display: grid;
  place-items: center;
  width: 24px;
  height: 24px;
  border: none;
  border-radius: 6px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.orch-icon-btn:hover {
  background: var(--bg-hover);
  color: var(--text-primary);
}

.orch-icon-btn:focus-visible,
.orch-canvas-btn:focus-visible,
.orch-row-btn:focus-visible {
  outline: 2px solid var(--accent-border);
  outline-offset: 1px;
}

/* Orchestrator */
.orch-agent {
  display: flex;
  align-items: flex-start;
  justify-content: space-between;
  gap: 8px;
  padding: 8px 10px;
  border-radius: 6px;
  border: 1px solid var(--accent-border);
  background: var(--accent-muted);
}

.orch-agent.manual {
  border-color: var(--border-subtle);
  background: var(--bg-surface);
}

.orch-agent-main {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.orch-agent-name {
  font-weight: 600;
}

.orch-agent-sub,
.orch-agent-mode {
  font-size: 11.5px;
  color: var(--text-secondary);
}

.orch-agent-mode {
  flex: none;
  white-space: nowrap;
}

/* Stats */
.orch-stats {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
  margin: 0;
  padding-bottom: 12px;
  border-bottom: 1px solid var(--border-subtle);
}

.orch-stat dt {
  font-size: 11px;
  color: var(--text-muted);
}

.orch-stat dd {
  margin: 2px 0 0;
  font-size: 15px;
  font-weight: 600;
  font-variant-numeric: tabular-nums;
}

.mono {
  font-family: var(--font-mono);
}

/* Timeline */
.orch-timeline {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
}

.orch-step {
  position: relative;
  display: flex;
  gap: 10px;
  padding-bottom: 10px;
}

.orch-step:last-child {
  padding-bottom: 0;
}

/* Connector between status icons. */
.orch-step:not(:last-child)::before {
  content: '';
  position: absolute;
  left: 6.5px;
  top: 18px;
  bottom: 2px;
  border-left: 1px solid var(--border-strong);
}

.orch-timeline.overlapping .orch-step:not(:last-child)::before {
  border-left-style: dashed;
}

.orch-step-icon {
  flex: none;
  width: 14px;
  height: 14px;
  margin-top: 2px;
  color: var(--status-ready);
}

.orch-step.is-completed .orch-step-icon {
  color: var(--status-completed);
}

.orch-step.is-running .orch-step-icon,
.orch-step.is-running .orch-step-title,
.orch-step.is-running .orch-step-state {
  color: var(--status-running);
}

.orch-step.is-attention .orch-step-icon,
.orch-step.is-attention .orch-step-state {
  color: var(--status-awaiting);
}

.orch-step.is-failed .orch-step-icon,
.orch-step.is-failed .orch-step-state {
  color: var(--status-failed);
}

.orch-step.is-queued .orch-step-title {
  color: var(--text-secondary);
}

.orch-step-body {
  flex: 1;
  min-width: 0;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.orch-step-head {
  display: flex;
  align-items: baseline;
  justify-content: space-between;
  gap: 8px;
}

.orch-step-title {
  font-weight: 600;
}

.orch-step-state {
  flex: none;
  font-size: 11px;
  color: var(--text-muted);
}

.orch-step-sub {
  font-size: 11.5px;
  color: var(--text-secondary);
}

.orch-activity {
  display: flex;
  flex-direction: column;
  gap: 2px;
  margin-top: 6px;
  padding: 6px 8px;
  border-radius: 6px;
  background: var(--bg-elevated);
}

.orch-activity-title {
  font-family: var(--font-mono);
  font-size: 11.5px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-activity-label {
  font-size: 11px;
  color: var(--text-muted);
}

/* Subagents */
.orch-subagents {
  border-top: 1px solid var(--border-subtle);
  padding-top: 8px;
}

.orch-row-btn {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 30px;
  list-style: none;
  cursor: pointer;
  color: var(--text-secondary);
  border-radius: 6px;
}

.orch-row-btn::-webkit-details-marker {
  display: none;
}

.orch-row-label {
  flex: 1;
  color: var(--text-primary);
}

.orch-row-count {
  font-variant-numeric: tabular-nums;
}

.orch-chevron {
  transition: transform 0.12s ease;
}

.orch-subagents[open] .orch-chevron {
  transform: rotate(90deg);
}

.orch-sub-list {
  list-style: none;
  margin: 4px 0 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.orch-sub-row {
  display: flex;
  align-items: center;
  gap: 8px;
  min-height: 24px;
  font-size: 12px;
}

.orch-dot {
  flex: none;
  width: 7px;
  height: 7px;
  border-radius: 50%;
  background: var(--status-ready);
}

.orch-sub-row.is-running .orch-dot {
  background: var(--status-running);
}

.orch-sub-row.is-completed .orch-dot {
  background: var(--status-completed);
}

.orch-sub-row.is-failed .orch-dot {
  background: var(--status-failed);
}

.orch-sub-title {
  flex: 1;
  min-width: 0;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-sub-state {
  flex: none;
  font-size: 11px;
  color: var(--text-muted);
}

.orch-empty {
  margin: 4px 0 0;
  font-size: 11.5px;
  color: var(--text-muted);
}

/* Canvas button + notes */
.orch-canvas-btn {
  display: flex;
  align-items: center;
  gap: 8px;
  height: 32px;
  padding: 0 10px;
  border-radius: 6px;
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font-size: 12.5px;
  cursor: pointer;
}

.orch-canvas-btn:hover {
  background: var(--bg-hover);
}

.orch-note {
  display: flex;
  gap: 6px;
  margin: 0;
  font-size: 11px;
  line-height: 1.45;
  color: var(--text-muted);
}

.orch-note svg {
  flex: none;
  margin-top: 1px;
}

.orch-note.is-warn {
  color: var(--status-awaiting);
}

/* Full-screen canvas */
.orch.is-expanded {
  gap: 16px;
  font-size: 14px;
}

.orch.is-expanded .orch-stat dd {
  font-size: 18px;
}
</style>
