<script setup lang="ts">
import type { OrchestrationSnapshot } from '../../utils/orchestrationGraph';

defineProps<{
  snapshot: OrchestrationSnapshot;
}>();
</script>

<template>
  <div class="orch-card" role="region" aria-label="Agent orchestration workflow">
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
      <span class="orch-mode">{{ snapshot.modeLabel }}</span>
    </div>

    <div class="orch-diagram">
      <div
        class="orch-root"
        :class="{ manual: snapshot.orchestratorEyebrow === 'DIRECT SESSION' }"
      >
        <div class="orch-root-eyebrow">{{ snapshot.orchestratorEyebrow }}</div>
        <div class="orch-root-name">{{ snapshot.orchestratorTitle }}</div>
        <div class="orch-root-sub">{{ snapshot.orchestratorSubtitle }}</div>
      </div>

      <svg class="orch-connector" viewBox="0 0 300 28" preserveAspectRatio="none" aria-hidden="true">
        <path
          d="M150 0V13M50 13H250M50 13V28M150 13V28M250 13V28"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
        />
      </svg>

      <div class="orch-stages">
        <div
          v-for="stage in snapshot.stages"
          :key="stage.id"
          class="orch-stage"
          :class="`is-${stage.status}`"
        >
          <div class="orch-stage-title">{{ stage.title }}</div>
          <div class="orch-stage-sub">{{ stage.subtitle }}</div>
          <div class="orch-stage-status" :class="`is-${stage.status}`">
            <span class="orch-status-dot" :class="`is-${stage.status}`" aria-hidden="true" />
            <span>{{ stage.statusLabel }}</span>
          </div>
        </div>
      </div>

      <svg class="orch-connector" viewBox="0 0 300 28" preserveAspectRatio="none" aria-hidden="true">
        <path
          d="M50 0V15M150 0V28M250 0V15M50 15H250"
          fill="none"
          stroke="currentColor"
          stroke-width="1.5"
          stroke-dasharray="4 3"
        />
      </svg>

      <div class="orch-consolidated">Consolidated results</div>
    </div>

    <div class="orch-metrics">
      <div class="orch-metric">
        <span class="orch-metric-label">Subagents</span>
        <span class="orch-metric-val">{{ snapshot.subagentsCount }}</span>
      </div>
      <div class="orch-metric">
        <span class="orch-metric-label">Completed</span>
        <span class="orch-metric-val">{{ snapshot.completedCount }}/{{ snapshot.totalStages }}</span>
      </div>
      <div class="orch-metric">
        <span class="orch-metric-label">Execution</span>
        <span class="orch-metric-val mono">{{ snapshot.executionTime }}</span>
      </div>
    </div>
  </div>
</template>

<style scoped>
.orch-card {
  display: flex;
  flex-direction: column;
  gap: 14px;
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

.orch-title-wrap {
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

.orch-diagram {
  display: flex;
  flex-direction: column;
  align-items: stretch;
}

.orch-root {
  align-self: center;
  min-width: min(210px, 100%);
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

.orch-stages {
  display: grid;
  grid-template-columns: repeat(3, minmax(0, 1fr));
  gap: 6px;
}

.orch-stage {
  padding: 8px 6px;
  border-radius: 8px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  display: flex;
  flex-direction: column;
  align-items: center;
  text-align: center;
  gap: 3px;
  min-width: 0;
}

.orch-stage.is-running {
  border-color: var(--accent-border);
}

.orch-stage-title {
  font-size: 11.5px;
  font-weight: 600;
  color: var(--text-primary);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-stage-sub {
  font-size: 10px;
  color: var(--text-muted);
  max-width: 100%;
  overflow: hidden;
  text-overflow: ellipsis;
  white-space: nowrap;
}

.orch-stage-status {
  margin-top: 2px;
  display: inline-flex;
  align-items: center;
  gap: 4px;
  font-size: 10.5px;
  font-weight: 500;
  color: var(--text-muted);
}

.orch-stage-status.is-completed {
  color: var(--status-completed);
}

.orch-stage-status.is-running {
  color: var(--status-running);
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

.orch-consolidated {
  align-self: center;
  padding: 5px 14px;
  border-radius: 7px;
  border: 1px solid var(--border-subtle);
  background: var(--bg-canvas);
  font-size: 11px;
  color: var(--text-secondary);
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

.mono {
  font-family: var(--font-mono);
  font-variant-numeric: tabular-nums;
}
</style>
