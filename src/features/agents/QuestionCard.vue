<script setup lang="ts">
import { computed, ref, watch } from 'vue';
import {
  answerIsComplete,
  formatAnswers,
  type AgentQuestion,
  type QuestionAnswer,
} from '../../utils/agentQuestions';

/**
 * Claude-style "the agent is asking you" card: one tab per question, options
 * as numbered rows (radio or checkbox), an "Other" free-text answer, and a
 * submit that sends the picks back as the next prompt.
 */

const props = defineProps<{
  questions: AgentQuestion[];
  /** A later user message exists, so the question was already answered. */
  answered: boolean;
  disabled?: boolean;
}>();

const emit = defineEmits<{
  (e: 'submit', text: string): void;
}>();

const answers = ref<QuestionAnswer[]>([]);
const activeIdx = ref(0);
const submitted = ref(false);

// The timeline is recomputed on every agent event, producing a new (but equal)
// array; key on content so in-progress picks aren't wiped.
watch(
  () => JSON.stringify(props.questions),
  () => {
    answers.value = props.questions.map(() => ({ selected: [], other: '' }));
    activeIdx.value = 0;
  },
  { immediate: true },
);

const active = computed(() => props.questions[activeIdx.value]);
const activeAnswer = computed(() => answers.value[activeIdx.value]);
const allAnswered = computed(() => answers.value.every((a) => answerIsComplete(a)));
const locked = computed(() => props.answered || submitted.value || !!props.disabled);

function toggle(label: string): void {
  if (locked.value) return;
  const a = activeAnswer.value;
  if (!a) return;
  if (active.value?.multiSelect) {
    a.selected = a.selected.includes(label)
      ? a.selected.filter((l) => l !== label)
      : [...a.selected, label];
    return;
  }
  a.selected = a.selected[0] === label ? [] : [label];
  a.other = '';
  // Single choice: advance to the next unanswered question.
  const next = answers.value.findIndex((x, i) => i > activeIdx.value && !answerIsComplete(x));
  if (next !== -1) activeIdx.value = next;
}

function onOtherInput(): void {
  const a = activeAnswer.value;
  if (a && !active.value?.multiSelect && a.other.trim()) a.selected = [];
}

function submit(): void {
  if (locked.value || !allAnswered.value) return;
  submitted.value = true;
  emit('submit', formatAnswers(props.questions, answers.value));
}

function tabLabel(q: AgentQuestion, idx: number): string {
  return q.header ?? `Question ${idx + 1}`;
}
</script>

<template>
  <div class="q-card" :class="{ locked }">
    <div class="q-top">
      <span class="q-badge">{{ answered || submitted ? 'Answered' : 'Needs your input' }}</span>
      <div v-if="questions.length > 1" class="q-tabs" role="tablist">
        <button
          v-for="(q, idx) in questions"
          :key="idx"
          type="button"
          role="tab"
          class="q-tab"
          :class="{ active: idx === activeIdx, done: answerIsComplete(answers[idx]) }"
          :aria-selected="idx === activeIdx"
          @click="activeIdx = idx"
        >
          <span class="q-tab-check">{{ answerIsComplete(answers[idx]) ? '✓' : '○' }}</span>
          {{ tabLabel(q, idx) }}
        </button>
      </div>
      <span v-else-if="active?.header" class="q-header">{{ active.header }}</span>
    </div>

    <template v-if="active && activeAnswer">
      <div class="q-text">{{ active.question }}</div>
      <div v-if="active.multiSelect" class="q-hint">Select all that apply</div>

      <div class="q-options" :role="active.multiSelect ? 'group' : 'radiogroup'">
        <button
          v-for="(opt, oIdx) in active.options"
          :key="opt.label"
          type="button"
          class="q-option"
          :class="{ selected: activeAnswer.selected.includes(opt.label) }"
          :role="active.multiSelect ? 'checkbox' : 'radio'"
          :aria-checked="activeAnswer.selected.includes(opt.label)"
          :disabled="locked"
          @click="toggle(opt.label)"
        >
          <span class="q-num">{{ oIdx + 1 }}</span>
          <span class="q-mark" :class="active.multiSelect ? 'box' : 'dot'" />
          <span class="q-opt-body">
            <span class="q-opt-label">{{ opt.label }}</span>
            <span v-if="opt.description" class="q-opt-desc">{{ opt.description }}</span>
          </span>
        </button>
        <label class="q-other" :class="{ filled: activeAnswer.other.trim() }">
          <span class="q-num">{{ active.options.length + 1 }}</span>
          <input
            v-model="activeAnswer.other"
            type="text"
            class="q-other-input"
            placeholder="Other — type your own answer"
            :disabled="locked"
            @input="onOtherInput"
            @keydown.enter.prevent="submit"
          />
        </label>
      </div>
    </template>

    <div v-if="!locked" class="q-actions">
      <span class="q-progress">
        {{ answers.filter((a) => answerIsComplete(a)).length }} / {{ questions.length }} answered
      </span>
      <button type="button" class="q-submit" :disabled="!allAnswered" @click="submit">
        Submit answers
      </button>
    </div>
  </div>
</template>

<style scoped>
.q-card {
  border: 1px solid var(--accent);
  border-radius: 10px;
  background: var(--bg-elevated);
  padding: 12px;
  display: flex;
  flex-direction: column;
  gap: 10px;
  font-size: 13px;
}

.q-card.locked {
  border-color: var(--border-subtle);
}

.q-top {
  display: flex;
  align-items: center;
  gap: 10px;
  flex-wrap: wrap;
}

.q-badge {
  font-size: 10px;
  font-weight: 600;
  letter-spacing: 0.06em;
  text-transform: uppercase;
  padding: 2px 6px;
  border-radius: 4px;
  background: var(--accent-muted);
  color: var(--text-primary);
}

.q-card.locked .q-badge {
  background: var(--bg-canvas);
  color: var(--text-muted);
}

.q-header {
  font-size: 11px;
  color: var(--text-muted);
}

.q-tabs {
  display: flex;
  gap: 4px;
  flex-wrap: wrap;
}

.q-tab {
  border: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-secondary);
  border-radius: 6px;
  padding: 2px 8px;
  font-size: 11px;
  cursor: pointer;
}

.q-tab.active {
  border-color: var(--accent);
  color: var(--text-primary);
}

.q-tab.done .q-tab-check {
  color: var(--ok);
}

.q-text {
  font-weight: 600;
  color: var(--text-primary);
  line-height: 1.45;
}

.q-hint {
  margin-top: -6px;
  font-size: 11px;
  color: var(--text-muted);
}

.q-options {
  display: flex;
  flex-direction: column;
  gap: 4px;
}

.q-option,
.q-other {
  display: flex;
  align-items: flex-start;
  gap: 8px;
  width: 100%;
  text-align: left;
  border: 1px solid var(--border-subtle);
  border-radius: 7px;
  background: var(--bg-canvas);
  color: var(--text-secondary);
  padding: 7px 10px;
  font: inherit;
  cursor: pointer;
}

.q-option:hover:not(:disabled),
.q-other:hover {
  border-color: var(--border-strong);
  color: var(--text-primary);
}

.q-option.selected,
.q-other.filled {
  border-color: var(--accent);
  background: var(--accent-muted);
  color: var(--text-primary);
}

.q-option:disabled {
  cursor: default;
}

.q-num {
  font-family: var(--font-mono);
  font-size: 11px;
  color: var(--text-muted);
  min-width: 12px;
  padding-top: 2px;
}

.q-mark {
  flex-shrink: 0;
  width: 12px;
  height: 12px;
  margin-top: 3px;
  border: 1.5px solid var(--border-strong);
}

.q-mark.dot {
  border-radius: 50%;
}

.q-mark.box {
  border-radius: 3px;
}

.q-option.selected .q-mark {
  border-color: var(--accent);
  background: var(--accent);
  box-shadow: inset 0 0 0 2px var(--bg-canvas);
}

.q-opt-body {
  display: flex;
  flex-direction: column;
  gap: 2px;
  min-width: 0;
}

.q-opt-label {
  font-weight: 500;
}

.q-opt-desc {
  font-size: 12px;
  color: var(--text-muted);
  line-height: 1.4;
}

.q-other {
  align-items: center;
  cursor: text;
}

.q-other-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  outline: none;
}

.q-actions {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 8px;
}

.q-progress {
  font-size: 11px;
  color: var(--text-muted);
}

.q-submit {
  border: 1px solid var(--accent);
  border-radius: 6px;
  background: var(--accent);
  color: var(--on-accent);
  padding: 5px 12px;
  font-size: 12px;
  font-weight: 600;
  cursor: pointer;
}

.q-submit:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}
</style>
