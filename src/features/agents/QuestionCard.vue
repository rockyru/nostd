<script setup lang="ts">
import { computed, onBeforeUnmount, onMounted, ref, watch } from 'vue';
import {
  answerIsComplete,
  formatAnswers,
  type AgentQuestion,
  type QuestionAnswer,
} from '../../utils/agentQuestions';

const props = defineProps<{
  questions: AgentQuestion[];
  /** A later user message exists, so the question was already answered. */
  answered: boolean;
  disabled?: boolean;
  /** Optional reply map when used for plain-text quick replies (sends concise reply text). */
  replyMap?: Record<string, string>;
  /** Show Skip button in footer. */
  allowSkip?: boolean;
}>();

const emit = defineEmits<{
  (e: 'submit', text: string): void;
  (e: 'skip'): void;
}>();

const answers = ref<QuestionAnswer[]>([]);
const activeIdx = ref(0);
const submitted = ref(false);
const otherInputRef = ref<HTMLInputElement | null>(null);

watch(
  () => JSON.stringify(props.questions),
  () => {
    answers.value = props.questions.map((q) => ({
      selected: !q.multiSelect && q.options.length > 0 ? [q.options[0].label] : [],
      other: '',
    }));
    activeIdx.value = 0;
  },
  { immediate: true },
);

const isWizard = computed(() => props.questions.length > 1);
const isFirstStep = computed(() => activeIdx.value === 0);
const isLastStep = computed(() => activeIdx.value >= props.questions.length - 1);
const active = computed(() => props.questions[activeIdx.value]);
const activeAnswer = computed(() => answers.value[activeIdx.value]);
const activeAnswered = computed(() => answerIsComplete(activeAnswer.value));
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
  a.selected = [label];
  a.other = '';
}

function selectOther(): void {
  if (locked.value) return;
  const a = activeAnswer.value;
  if (a && !active.value?.multiSelect) {
    a.selected = [];
  }
  otherInputRef.value?.focus();
}

function onOtherInput(): void {
  const a = activeAnswer.value;
  if (a && !active.value?.multiSelect && a.other.trim()) {
    a.selected = [];
  }
}

function goPrev(): void {
  if (locked.value || isFirstStep.value) return;
  activeIdx.value -= 1;
}

function goNext(): void {
  if (locked.value || isLastStep.value || !activeAnswered.value) return;
  activeIdx.value += 1;
}

function primaryAction(): void {
  if (locked.value) return;
  if (!isLastStep.value) {
    goNext();
    return;
  }
  submit();
}

function submit(): void {
  if (locked.value || !allAnswered.value) return;
  submitted.value = true;
  if (props.replyMap && props.questions.length === 1) {
    const a = answers.value[0];
    if (a?.other.trim()) {
      emit('submit', a.other.trim());
      return;
    }
    const picked = a?.selected[0];
    if (picked && props.replyMap[picked]) {
      emit('submit', props.replyMap[picked]);
      return;
    }
  }
  emit('submit', formatAnswers(props.questions, answers.value));
}

function onSkip(): void {
  if (locked.value) return;
  if (!isLastStep.value) {
    activeIdx.value += 1;
    return;
  }
  submitted.value = true;
  emit('skip');
}

function onKeydown(ev: KeyboardEvent): void {
  if (locked.value) return;
  if ((ev.metaKey || ev.ctrlKey) && ev.key === 'Enter') {
    const activeTag = (document.activeElement as HTMLElement | null)?.tagName;
    if (activeTag === 'TEXTAREA') return;
    if (!isLastStep.value && activeAnswered.value) {
      ev.preventDefault();
      goNext();
    } else if (isLastStep.value && allAnswered.value) {
      ev.preventDefault();
      submit();
    }
  }
}

onMounted(() => {
  window.addEventListener('keydown', onKeydown);
});

onBeforeUnmount(() => {
  window.removeEventListener('keydown', onKeydown);
});
</script>

<template>
  <div class="q-panel" :class="{ locked }" role="region" aria-label="Question wizard">
    <div class="q-header-band">
      <div v-if="isWizard" class="q-wizard-meta">
        <span class="q-step-label">
          Step {{ activeIdx + 1 }} of {{ questions.length }}
          <template v-if="active?.header"> · {{ active.header }}</template>
        </span>
        <div class="q-step-dots" aria-hidden="true">
          <button
            v-for="(_, idx) in questions"
            :key="idx"
            type="button"
            class="q-step-dot"
            :class="{ active: idx === activeIdx, done: answerIsComplete(answers[idx]) }"
            :disabled="locked"
            :title="`Go to question ${idx + 1}`"
            @click="activeIdx = idx"
          />
        </div>
      </div>
      <div v-if="active" class="q-title">{{ active.question }}</div>
      <ul v-if="active?.details?.length" class="q-details">
        <li v-for="(d, i) in active.details" :key="i">{{ d }}</li>
      </ul>
      <div v-if="active?.multiSelect" class="q-subtitle">Select all that apply</div>
    </div>

    <div
      v-if="active && activeAnswer"
      class="q-list"
      :role="active.multiSelect ? 'group' : 'radiogroup'"
    >
      <button
        v-for="opt in active.options"
        :key="opt.label"
        type="button"
        class="q-row"
        :class="{ selected: activeAnswer.selected.includes(opt.label) }"
        :role="active.multiSelect ? 'checkbox' : 'radio'"
        :aria-checked="activeAnswer.selected.includes(opt.label)"
        :disabled="locked"
        @click="toggle(opt.label)"
      >
        <span
          class="q-radio"
          :class="{
            checkbox: active.multiSelect,
            checked: activeAnswer.selected.includes(opt.label),
          }"
        />
        <span class="q-row-body">
          <span class="q-row-label">{{ opt.label }}</span>
          <span v-if="opt.description" class="q-row-desc">{{ opt.description }}</span>
        </span>
      </button>

      <div
        class="q-row q-row-other"
        :class="{ selected: activeAnswer.other.trim().length > 0 }"
        @click="selectOther"
      >
        <span
          class="q-radio"
          :class="{
            checkbox: active.multiSelect,
            checked: activeAnswer.other.trim().length > 0,
          }"
        />
        <input
          ref="otherInputRef"
          v-model="activeAnswer.other"
          type="text"
          class="q-other-input"
          :placeholder="active.options.length > 0 ? 'Other' : 'Type your answer'"
          :aria-label="active.options.length > 0 ? 'Other answer' : 'Your answer'"
          :disabled="locked"
          @input="onOtherInput"
          @keydown.enter.prevent="primaryAction"
        />
      </div>
    </div>

    <div v-if="!locked" class="q-footer">
      <button
        v-if="isWizard && !isFirstStep"
        type="button"
        class="q-back-btn"
        @click="goPrev"
      >
        ← Back
      </button>
      <div class="q-footer-spacer" />
      <button v-if="allowSkip !== false" type="button" class="q-skip-btn" @click="onSkip">
        {{ isLastStep ? 'Skip' : 'Skip step' }}
      </button>
      <button
        type="button"
        class="q-submit-btn"
        :disabled="isLastStep ? !allAnswered : !activeAnswered"
        :title="isLastStep ? 'Submit (⌘↵)' : 'Next question (⌘↵)'"
        @click="primaryAction"
      >
        <span>{{ isLastStep ? 'Submit' : 'Next' }}</span>
        <span class="q-keys" aria-hidden="true">
          <kbd>⌘</kbd><kbd>↵</kbd>
        </span>
      </button>
    </div>
  </div>
</template>

<style scoped>
.q-panel {
  width: 100%;
  flex: 0 0 auto;
  border: 1px solid var(--border-strong);
  border-radius: 12px;
  background: var(--bg-surface);
  overflow: hidden;
  display: flex;
  flex-direction: column;
}

.q-panel.locked {
  border-color: var(--border-subtle);
  opacity: 0.78;
}

.q-header-band {
  padding: 12px 16px;
  background: var(--bg-elevated);
  border-bottom: 1px solid var(--border-subtle);
  display: flex;
  flex-direction: column;
  gap: 6px;
}

.q-wizard-meta {
  display: flex;
  align-items: center;
  justify-content: space-between;
  gap: 10px;
}

.q-step-label {
  font-size: 11px;
  font-weight: 600;
  text-transform: uppercase;
  letter-spacing: 0.04em;
  color: var(--text-muted);
}

.q-step-dots {
  display: flex;
  align-items: center;
  gap: 5px;
}

.q-step-dot {
  width: 18px;
  height: 4px;
  border-radius: 999px;
  border: none;
  padding: 0;
  background: var(--border-strong);
  cursor: pointer;
  transition: background-color 120ms ease, width 120ms ease;
}

.q-step-dot.done {
  background: rgba(59, 130, 246, 0.55);
}

.q-step-dot.active {
  width: 26px;
  background: #3b82f6;
}

.q-title {
  font-size: 13.5px;
  font-weight: 500;
  color: var(--text-primary);
  line-height: 1.45;
}

.q-details {
  margin: 4px 0 0;
  padding-left: 18px;
  font-size: 12px;
  line-height: 1.45;
  color: var(--text-secondary);
  overflow-wrap: anywhere;
}

.q-subtitle {
  font-size: 11.5px;
  color: var(--text-muted);
}

.q-list {
  display: flex;
  flex-direction: column;
}

.q-row {
  display: flex;
  align-items: flex-start;
  gap: 12px;
  width: 100%;
  text-align: left;
  padding: 13px 16px;
  border: none;
  border-bottom: 1px solid var(--border-subtle);
  background: transparent;
  color: var(--text-primary);
  font: inherit;
  cursor: pointer;
  transition: background-color 100ms ease;
}

.q-row:last-child {
  border-bottom: none;
}

.q-row:hover:not(:disabled) {
  background: rgba(255, 255, 255, 0.03);
}

.q-row:disabled {
  cursor: default;
}

.q-radio {
  flex-shrink: 0;
  width: 16px;
  height: 16px;
  margin-top: 2px;
  border-radius: 50%;
  border: 1.5px solid var(--border-strong);
  background: transparent;
  position: relative;
  transition: border-color 100ms ease, background-color 100ms ease;
}

.q-radio.checkbox {
  border-radius: 4px;
}

.q-radio.checked {
  border-color: #3b82f6;
  background: #3b82f6;
}

.q-radio.checked::after {
  content: '';
  position: absolute;
  inset: 4px;
  border-radius: 50%;
  background: #ffffff;
}

.q-radio.checkbox.checked::after {
  border-radius: 1px;
}

.q-row-body {
  display: flex;
  flex-direction: column;
  gap: 4px;
  min-width: 0;
  flex: 1;
}

.q-row-label {
  font-size: 13.5px;
  font-weight: 500;
  color: var(--text-primary);
  line-height: 1.35;
}

.q-row-desc {
  font-size: 12.5px;
  color: var(--text-secondary);
  line-height: 1.45;
  white-space: normal;
  overflow-wrap: anywhere;
}

.q-row-other {
  align-items: center;
  cursor: text;
}

.q-row-other .q-radio {
  margin-top: 0;
}

.q-other-input {
  flex: 1;
  min-width: 0;
  border: none;
  background: transparent;
  color: var(--text-primary);
  font-size: 13.5px;
  outline: none;
}

.q-other-input::placeholder {
  color: var(--text-secondary);
}

.q-footer {
  display: flex;
  align-items: center;
  gap: 10px;
  padding: 10px 16px 14px;
}

.q-footer-spacer {
  flex: 1;
}

.q-back-btn,
.q-skip-btn {
  border: 1px solid var(--border-strong);
  border-radius: 8px;
  background: var(--bg-hover);
  color: var(--text-primary);
  padding: 6px 14px;
  font-size: 12.5px;
  font-weight: 500;
  cursor: pointer;
}

.q-back-btn:hover,
.q-skip-btn:hover {
  filter: brightness(1.1);
}

.q-submit-btn {
  display: inline-flex;
  align-items: center;
  gap: 8px;
  border: none;
  border-radius: 8px;
  background: var(--text-primary);
  color: var(--bg-canvas);
  padding: 6px 12px 6px 14px;
  font-size: 12.5px;
  font-weight: 600;
  cursor: pointer;
}

.q-submit-btn:hover:not(:disabled) {
  filter: brightness(0.92);
}

.q-submit-btn:disabled {
  opacity: 0.45;
  cursor: not-allowed;
}

.q-keys {
  display: inline-flex;
  align-items: center;
  gap: 3px;
}

.q-keys kbd {
  display: inline-flex;
  align-items: center;
  justify-content: center;
  min-width: 18px;
  height: 18px;
  padding: 0 4px;
  border-radius: 4px;
  border: 1px solid rgba(128, 128, 128, 0.35);
  font-family: var(--font-sans);
  font-size: 10.5px;
  font-weight: 500;
  line-height: 1;
}
</style>
