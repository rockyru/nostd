<script setup lang="ts">
import { ref } from 'vue';
import type { OrchestrationSnapshot } from '../../utils/orchestrationGraph';

withDefaults(
  defineProps<{
    snapshot: OrchestrationSnapshot;
    /** Full-screen canvas: always horizontal, larger type, no expand control. */
    expanded?: boolean;
  }>(),
  { expanded: false },
);

const emit = defineEmits<{ expand: [] }>();

const view = ref<'workflow' | 'subagents'>('workflow');
</script>

<template>
  <div
    class="orch-card"
    :class="{ 'is-expanded': expanded }"
    role="region"
    aria-label="Agent orchestration workflow"
  >
    <div class="orch-head">
      <div class="orch-title-wrap">
        <svg
          class="orch-icon"
          viewBox="0 0 24 24"
          width="15"
          height="15"
          fill="none"
          stroke="currentColor"
          stroke-width="1.8"
          stroke-linecap="round"
          stroke-linejoin="round"
          aria-hidden="true"
        >
          <circle cx="12" cy="5.5" r="2.2" />
          <circle cx="5.5" cy="17.5" r="2" />
          <circle cx="12" cy="17.5" r="2" />
          <circle cx="18.5" cy="17.5" r="2" />
          <path d="M12 7.7v3.8M5.5 11.5h13M5.5 11.5v4M12 11.5v4M18.5 11.5v4" />
        </svg>
        <span class="orch-title">Agent orchestration</span>
      </div>
      <div class="orch-head-right">
        <span class="orch-mode">{{ snapshot.modeLabel }}</span>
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
      </div>
    </div>

    <div class="orch-views" role="tablist" aria-label="Orchestration views">
      <button
        type="button"
        role="tab"
        class="orch-view-tab"
        :class="{ active: view === 'workflow' }"
        :aria-selected="view === 'workflow'"
        @click="view = 'workflow'"
      >
        Workflow
      </button>
      <button
        type="button"
        role="tab"
        class="orch-view-tab"
        :class="{ active: view === 'subagents' }"
        :aria-selected="view === 'subagents'"
        @click="view = 'subagents'"
      >
        Subagents
        <span class="orch-view-count">{{ snapshot.subagentsCount }}</span>
      </button>
    </div>

    <div v-if="view === 'workflow'" class="orch-diagram">
      <div
        class="orch-root"
        :class="{ manual: snapshot.orchestratorEyebrow === 'DIRECT SESSION' }"
      >
        <div class="orch-root-eyebrow">{{ snapshot.orchestratorEyebrow }}</div>
        <div class="orch-root-name">{{ snapshot.orchestratorTitle }}</div>
        <div class="orch-root-sub">{{ snapshot.orchestratorSubtitle }}</div>
      </div>

      <svg
        class="orch-connector h-only"
        viewBox="0 0 300 28"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <path
          d="M150 0V13M50 13H250M50 13V28M150 13V28M250 13V28"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          vector-effect="non-scaling-stroke"
        />
      </svg>

      <ol class="orch-stages">
        <li
          v-for="stage in snapshot.stages"
          :key="stage.id"
          class="orch-stage"
          :class="`is-${stage.status}`"
        >
          <div class="orch-stage-text">
            <div class="orch-stage-title">{{ stage.title }}</div>
            <div class="orch-stage-sub">{{ stage.subtitle }}</div>
          </div>
          <div class="orch-stage-status" :class="`is-${stage.status}`">
            <span class="orch-status-dot" :class="`is-${stage.status}`" aria-hidden="true" />
            <span>{{ stage.statusLabel }}</span>
          </div>
        </li>
      </ol>

      <svg
        class="orch-connector h-only"
        viewBox="0 0 300 28"
        preserveAspectRatio="none"
        aria-hidden="true"
      >
        <path
          d="M50 0V15M150 0V28M250 0V15M50 15H250"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-dasharray="4 3"
          vector-effect="non-scaling-stroke"
        />
      </svg>
      <div class="orch-v-tail v-only" aria-hidden="true" />

      <div class="orch-consolidated">Consolidated results</div>
      <p class="orch-note">Stages are inferred from observed tool activity, not reported by the provider.</p>
    </div>

    <div v-else class="orch-subagents">
      <ul v-if="snapshot.subagents.length" class="orch-sub-list">
        <li v-for="sub in snapshot.subagents" :key="sub.id" class="orch-sub-row">
          <span class="orch-status-dot" :class="`is-${sub.status}`" aria-hidden="true" />
          <span class="orch-sub-title" :title="sub.title">{{ sub.title }}</span>
          <span class="orch-stage-status" :class="`is-${sub.status}`">{{ sub.statusLabel }}</span>
        </li>
      </ul>
      <p v-else class="orch-empty">
        No subagents reported this turn. The provider is handling the work in a single agent.
      </p>
      <p class="orch-note">Only delegations the provider actually reported are listed here.</p>
    </div>

    <div class="orch-metrics">
      <div class="orch-metric">
        <span class="orch-metric-label">Subagents</span>
        <span class="orch-metric-val">{{ snapshot.subagentsCount }}</span>
      </div>
      <div class="orch-metric">
        <span class="orch-metric-label">Stages</span>
        <span class="orch-metric-val">{{ snapshot.completedCount }}/{{ snapshot.totalStages }}</span>
      </div>
      <div class="orch-metric">
        <span class="orch-metric-label">Execution</span>
        <span class="orch-metric-val mono">{{ snapshot.executionTime }}</span>
      </div>
    </div>

    <button v-if="!expanded" type="button" class="orch-open-canvas" @click="emit('expand')">
      <span>Open orchestration canvas</span>
      <svg viewBox="0 0 16 16" width="12" height="12" aria-hidden="true">
        <path
          d="M5 11l6-6M6 5h5v5"
          fill="none"
          stroke="currentColor"
          stroke-width="1.4"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
    </button>
  </div>
</template>

<style scoped>
.orch-card {
  container-type: inline-size;
  display: flex;
  flex-direction: column;
  gap: 12px;
  padding: 12px;
  border-radius: 10px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-surface);
}

.orch-head {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.orch-title-wrap,
.orch-head-right {
  display: inline-flex;
  align-items: center;
  gap: 6px;
}

.orch-icon {
  color: var(--accent);
  flex-shrink: 0;
}

.orch-title {
  font-size: 12.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.orch-mode {
  font-size: 11px;
  color: var(--text-muted);
}

.orch-icon-btn {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  width: 22px;
  height: 22px;
  border: none;
  border-radius: 5px;
  background: transparent;
  color: var(--text-muted);
  cursor: pointer;
}

.orch-icon-btn:hover {
  background: var(--bg-elevated);
  color: var(--text-primary);
}

.orch-views {
  display: flex;
  gap: 14px;
  border-bottom: 1px solid var(--border-subtle);
}

.orch-view-tab {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  padding: 4px 1px 7px;
  margin-bottom: -1px;
  border: none;
  border-bottom: 2px solid transparent;
  background: transparent;
  font-size: 11.5px;
  font-weight: 500;
  color: var(--text-muted);
  cursor: pointer;
}

.orch-view-tab.active {
  color: var(--text-primary);
  border-bottom-color: var(--accent);
}

.orch-view-count {
  font-size: 10px;
  color: var(--text-muted);
  font-variant-numeric: tabular-nums;
}

.orch-diagram {
  display: flex;
  flex-direction: column;
  align-items: stretch;
}

.orch-root {
  align-self: stretch;
  padding: 10px 14px;
  border-radius: 9px;
  border: 1px solid var(--accent-border);
  background: var(--accent-muted);
  text-align: center;
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.orch-root.manual {
  border-color: var(--border-strong);
  background: var(--bg-elevated);
}

.orch-root-eyebrow {
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.06em;
  color: var(--accent);
}

.orch-root.manual .orch-root-eyebrow {
  color: var(--text-muted);
}

.orch-root-name {
  font-size: 13.5px;
  font-weight: 600;
  color: var(--text-primary);
}

.orch-root-sub {
  font-size: 11px;
  color: var(--text-secondary);
}

.orch-connector {
  width: 100%;
  height: 24px;
  color: var(--border-strong);
  display: block;
}

/* ---- Compact (default): vertical rail ---- */
.h-only {
  display: none;
}

.orch-stages {
  list-style: none;
  margin: 0;
  padding: 10px 0 0 14px;
  display: flex;
  flex-direction: column;
  gap: 8px;
  position: relative;
}

/* Rail segment per stage: from the previous item down to this stage's elbow. */
.orch-stages > .orch-stage::after {
  content: '';
  position: absolute;
  left: -10px;
  top: -10px;
  height: calc(50% + 10px);
  width: 1.5px;
  background: var(--border-strong);
}

.orch-stages > .orch-stage:not(:last-child)::after {
  height: calc(100% + 10px);
}

.orch-stage {
  position: relative;
  padding: 9px 11px;
  border-radius: 8px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
}

.orch-stages > .orch-stage::before {
  content: '';
  position: absolute;
  left: -10px;
  top: 50%;
  width: 10px;
  height: 1.5px;
  background: var(--border-strong);
}

.orch-stage.is-running {
  border-color: var(--accent-border);
}

.orch-stage-text {
  display: flex;
  flex-direction: column;
  gap: 1px;
  min-width: 0;
}

.orch-stage-title {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-primary);
}

.orch-stage-sub {
  font-size: 10.5px;
  color: var(--text-muted);
}

.orch-v-tail {
  align-self: center;
  width: 0;
  height: 12px;
  border-left: 1.5px dashed var(--border-strong);
}

/* ---- Wide inspector or canvas: horizontal graph ---- */
@container (min-width: 420px) {
  .h-only {
    display: block;
  }

  .v-only {
    display: none;
  }

  .orch-root {
    align-self: center;
    min-width: 220px;
  }

  .orch-stages {
    display: grid;
    grid-template-columns: repeat(3, minmax(0, 1fr));
    gap: 8px;
    padding: 0;
  }

  .orch-stages > .orch-stage::after,
  .orch-stages > .orch-stage::before {
    display: none;
  }

  .orch-stage {
    align-items: center;
    text-align: center;
  }
}

.orch-stage-status {
  display: inline-flex;
  align-items: center;
  gap: 5px;
  font-size: 10.5px;
  font-weight: 500;
  color: var(--text-muted);
  white-space: nowrap;
}

.orch-stage-status.is-completed {
  color: var(--status-completed);
}

.orch-stage-status.is-running {
  color: var(--status-running);
}

.orch-stage-status.is-failed {
  color: var(--status-failed);
}

.orch-status-dot {
  width: 6px;
  height: 6px;
  border-radius: 50%;
  background: var(--status-ready);
  flex-shrink: 0;
}

.orch-status-dot.is-completed {
  background: var(--status-completed);
}

.orch-status-dot.is-running {
  background: var(--status-running);
}

.orch-status-dot.is-failed {
  background: var(--status-failed);
}

.orch-consolidated {
  align-self: center;
  padding: 5px 14px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  font-size: 11px;
  color: var(--text-secondary);
}

.orch-note,
.orch-empty {
  margin: 10px 0 0;
  font-size: 10.5px;
  line-height: 1.45;
  color: var(--text-muted);
}

.orch-empty {
  margin-top: 2px;
  color: var(--text-secondary);
}

.orch-sub-list {
  list-style: none;
  margin: 0;
  padding: 0;
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.orch-sub-row {
  display: flex;
  align-items: center;
  gap: 8px;
  padding: 7px 9px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  min-width: 0;
}

.orch-sub-title {
  flex: 1;
  min-width: 0;
  font-size: 11.5px;
  color: var(--text-primary);
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-metrics {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 8px;
  padding-top: 10px;
  border-top: 1px solid var(--border-subtle);
}

.orch-metric {
  display: flex;
  flex-direction: column;
  gap: 2px;
}

.orch-metric-label {
  font-size: 10.5px;
  color: var(--text-muted);
}

.orch-metric-val {
  font-size: 13px;
  font-weight: 600;
  color: var(--text-primary);
}

.orch-open-canvas {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
  padding: 7px 9px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  font-size: 11.5px;
  color: var(--text-secondary);
  cursor: pointer;
}

.orch-open-canvas:hover {
  color: var(--text-primary);
  border-color: var(--border-strong);
}

.mono {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
}

/* ---- Full-screen canvas ---- */
.orch-card.is-expanded {
  border: none;
  background: transparent;
  padding: 0;
  gap: 18px;
}

.orch-card.is-expanded .orch-title {
  font-size: 14px;
}

.orch-card.is-expanded .orch-stage {
  padding: 14px 12px;
}

.orch-card.is-expanded .orch-stage-title {
  font-size: 13.5px;
}

.orch-card.is-expanded .orch-connector {
  height: 36px;
}
</style>
