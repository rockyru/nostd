<script setup lang="ts">
import { computed, reactive, ref, watch } from 'vue';
import {
  createReleasePlan,
  deleteReleasePlan,
  formatIpcError,
  githubListWorkflowRuns,
  githubListWorkflows,
  listReleasePlans,
  openGithubUrl,
  repoGithubSlug,
  runReleaseStep,
  updateReleaseStep,
} from '../../ipc/client';
import type {
  GitHubWorkflowDef,
  ReleasePlan,
  ReleaseStep,
  ReleaseStepInput,
  ReleaseStepKind,
} from '../../ipc/types';
import { useWorkspaceStore } from '../../stores/workspace';
import {
  canMark,
  canRun,
  canSkip,
  confirmText,
  isProduction,
  layersOf,
  matchDispatchedRun,
  runStepStatus,
  stepUnlocked,
} from '../../utils/workspaceRelease';

const workspace = useWorkspaceStore();
const group = computed(() => workspace.activeGroup);

const plans = ref<ReleasePlan[]>([]);
const error = ref<string | null>(null);
const busy = ref(false);
const slugs = reactive<Record<string, string | null>>({});

const plan = computed(() => plans.value[0] ?? null);

function repoName(id: string): string {
  return group.value?.repos.find((r) => r.workspaceId === id)?.name ?? 'Removed repository';
}

async function slugFor(id: string): Promise<string | null> {
  if (id in slugs) return slugs[id];
  try {
    const r = await repoGithubSlug(id);
    slugs[id] = r.slug ? `${r.slug.owner}/${r.slug.repo}` : null;
  } catch {
    slugs[id] = null;
  }
  return slugs[id];
}

async function load(): Promise<void> {
  const g = group.value;
  plans.value = [];
  if (!g) return;
  try {
    plans.value = await listReleasePlans(g.id);
  } catch (e) {
    error.value = formatIpcError(e);
  }
}
watch(() => group.value?.id, () => void load(), { immediate: true });

// ---- Builder ---------------------------------------------------------------
interface Draft {
  include: boolean;
  kind: ReleaseStepKind;
  workflowId: string;
  gitRef: string;
  environment: string;
  label: string;
}
const building = ref(false);
const planName = ref('');
const drafts = reactive<Record<string, Draft>>({});
const workflows = reactive<Record<string, GitHubWorkflowDef[] | 'none' | 'loading'>>({});

function startBuilding(): void {
  const g = group.value;
  if (!g) return;
  building.value = true;
  error.value = null;
  planName.value = '';
  for (const r of g.repos) {
    drafts[r.workspaceId] = {
      include: true,
      kind: 'manual',
      workflowId: '',
      gitRef: r.defaultBranch ?? 'main',
      environment: 'staging',
      label: '',
    };
  }
}

async function loadWorkflows(id: string): Promise<void> {
  if (workflows[id] && workflows[id] !== 'none') return;
  workflows[id] = 'loading';
  const slug = await slugFor(id);
  if (!slug) {
    workflows[id] = 'none';
    return;
  }
  try {
    const res = await githubListWorkflows(slug);
    const list = (res.data ?? []).filter((w) => w.state === 'active');
    workflows[id] = list.length ? list : 'none';
    const d = drafts[id];
    if (d && !d.workflowId && list.length) d.workflowId = String(list[0].id);
  } catch {
    workflows[id] = 'none';
  }
}

function onKind(id: string): void {
  if (drafts[id]?.kind === 'dispatch-workflow') void loadWorkflows(id);
}

function workflowList(id: string): GitHubWorkflowDef[] {
  const w = workflows[id];
  return Array.isArray(w) ? w : [];
}

async function createPlan(): Promise<void> {
  const g = group.value;
  if (!g) return;
  const steps: ReleaseStepInput[] = [];
  for (const r of g.repos) {
    const d = drafts[r.workspaceId];
    if (!d?.include) continue;
    if (d.kind === 'dispatch-workflow') {
      const wf = workflowList(r.workspaceId).find((w) => String(w.id) === d.workflowId);
      steps.push({
        repoId: r.workspaceId,
        kind: d.kind,
        workflowId: d.workflowId,
        workflowName: wf?.name ?? null,
        gitRef: d.gitRef,
        environment: d.environment,
      });
    } else {
      steps.push({ repoId: r.workspaceId, kind: 'manual', label: d.label });
    }
  }
  busy.value = true;
  error.value = null;
  try {
    const p = await createReleasePlan(g.id, planName.value, steps);
    plans.value = [p, ...plans.value];
    building.value = false;
  } catch (e) {
    error.value = formatIpcError(e);
  } finally {
    busy.value = false;
  }
}

// ---- Steps -----------------------------------------------------------------
type Pending =
  | { kind: 'run'; step: ReleaseStep; text: string; production: boolean; approved: boolean }
  | { kind: 'skip'; step: ReleaseStep }
  | { kind: 'mark'; step: ReleaseStep; outcome: 'succeeded' | 'failed'; link: string; note: string };
const pending = ref<Pending | null>(null);

async function askRun(step: ReleaseStep): Promise<void> {
  const slug = await slugFor(step.repoId);
  pending.value = {
    kind: 'run',
    step,
    text: confirmText(step, repoName(step.repoId), slug),
    production: isProduction(step),
    approved: false,
  };
}

function replace(p: ReleasePlan): void {
  plans.value = plans.value.map((x) => (x.id === p.id ? p : x));
}

async function confirmPending(): Promise<void> {
  const pnd = pending.value;
  const p = plan.value;
  if (!pnd || !p) return;
  busy.value = true;
  error.value = null;
  try {
    if (pnd.kind === 'run') {
      if (pnd.production && !pnd.approved) return;
      replace(await runReleaseStep(p.id, pnd.step.repoId, pnd.production && pnd.approved));
    } else if (pnd.kind === 'skip') {
      replace(await updateReleaseStep(p.id, pnd.step.repoId, 'skipped'));
    } else {
      replace(
        await updateReleaseStep(p.id, pnd.step.repoId, pnd.outcome, {
          runUrl: pnd.link || null,
          note: pnd.note || null,
        }),
      );
    }
    pending.value = null;
  } catch (e) {
    error.value = formatIpcError(e);
    await load();
    pending.value = null;
  } finally {
    busy.value = false;
  }
}

async function retry(step: ReleaseStep): Promise<void> {
  const p = plan.value;
  if (!p) return;
  try {
    replace(await updateReleaseStep(p.id, step.repoId, 'pending'));
  } catch (e) {
    error.value = formatIpcError(e);
  }
}

/** Reads the dispatched run back from GitHub and records its status. */
async function checkStatus(step: ReleaseStep): Promise<void> {
  const p = plan.value;
  if (!p) return;
  error.value = null;
  try {
    const slug = await slugFor(step.repoId);
    if (!slug) throw new Error('Repository has no GitHub remote');
    const runs = (await githubListWorkflowRuns(slug, 1, 30)).data ?? [];
    const run = matchDispatchedRun(step, runs);
    if (!run) {
      error.value = `No run found yet for ${repoName(step.repoId)}; try again shortly.`;
      return;
    }
    const status = runStepStatus(run);
    if (status === 'running') {
      if (step.runId == null) {
        // Remember which run is ours; status stays running.
        step.runId = run.id;
        step.runUrl = run.htmlUrl;
      }
      return;
    }
    replace(
      await updateReleaseStep(p.id, step.repoId, status, {
        runId: run.id,
        runUrl: run.htmlUrl,
        note: status === 'failed' ? `Run concluded ${run.conclusion}` : null,
      }),
    );
  } catch (e) {
    error.value = formatIpcError(e);
  }
}

function openLink(url: string): void {
  if (url.startsWith('https://github.com/')) void openGithubUrl(url).catch(() => undefined);
}

async function removePlan(): Promise<void> {
  const p = plan.value;
  if (!p) return;
  await deleteReleasePlan(p.id);
  plans.value = plans.value.filter((x) => x.id !== p.id);
}

function statusLabel(s: string): string {
  return s.charAt(0).toUpperCase() + s.slice(1);
}
</script>

<template>
  <section v-if="group && group.repos.length > 0" class="rel" data-testid="workspace-release">
    <header>
      <h3>Coordinated release</h3>
      <span class="sub">Runs in dependency order; every step needs your confirmation.</span>
      <button v-if="!building" type="button" class="btn" data-testid="release-new" @click="startBuilding">
        New release plan
      </button>
    </header>
    <p v-if="error" class="err" data-testid="release-error">{{ error }}</p>

    <div v-if="building" class="builder" data-testid="release-builder">
      <input v-model="planName" class="input" placeholder="Release name (e.g. v2.1)" data-testid="release-name" />
      <div
        v-for="r in group.repos"
        :key="r.workspaceId"
        class="draft"
        data-testid="release-draft"
        :data-repo="r.name"
      >
        <label class="inc"><input v-model="drafts[r.workspaceId].include" type="checkbox" /> {{ r.name }}</label>
        <template v-if="drafts[r.workspaceId].include">
          <select v-model="drafts[r.workspaceId].kind" class="input" data-testid="release-kind" @change="onKind(r.workspaceId)">
            <option value="manual">Manual checklist item</option>
            <option value="dispatch-workflow">Dispatch GitHub workflow</option>
          </select>
          <template v-if="drafts[r.workspaceId].kind === 'dispatch-workflow'">
            <span v-if="workflows[r.workspaceId] === 'loading'" class="sub">Loading workflows…</span>
            <span v-else-if="workflows[r.workspaceId] === 'none'" class="sub">No dispatchable workflows (or no GitHub remote)</span>
            <select v-else v-model="drafts[r.workspaceId].workflowId" class="input" data-testid="release-workflow">
              <option v-for="w in workflowList(r.workspaceId)" :key="w.id" :value="String(w.id)">{{ w.name }}</option>
            </select>
            <input v-model="drafts[r.workspaceId].gitRef" class="input short" placeholder="ref" data-testid="release-ref" />
            <input v-model="drafts[r.workspaceId].environment" class="input short" placeholder="environment" data-testid="release-env" />
          </template>
          <input
            v-else
            v-model="drafts[r.workspaceId].label"
            class="input"
            placeholder="What to do (e.g. publish package)"
            data-testid="release-label"
          />
        </template>
      </div>
      <div class="actions">
        <button type="button" class="btn primary" data-testid="release-create" :disabled="busy" @click="createPlan">
          Create plan
        </button>
        <button type="button" class="btn" @click="building = false">Cancel</button>
      </div>
    </div>

    <div v-if="plan && !building" class="plan" data-testid="release-plan">
      <div class="plan-head">
        <strong>{{ plan.name }}</strong>
        <button type="button" class="btn small" data-testid="release-delete" @click="removePlan">Delete plan</button>
      </div>
      <div v-for="(layer, i) in layersOf(plan)" :key="i" class="layer">
        <div class="layer-head">
          Step {{ i + 1 }}
          <span v-if="layer[0] && !stepUnlocked(plan, layer[0].repoId)" class="locked" data-testid="release-locked">
            Locked until earlier steps succeed or are skipped
          </span>
        </div>
        <div
          v-for="s in layer"
          :key="s.repoId"
          class="step"
          data-testid="release-step"
          :data-repo="repoName(s.repoId)"
          :data-status="s.status"
        >
          <span class="dot" :class="s.status" />
          <strong>{{ repoName(s.repoId) }}</strong>
          <span v-if="s.kind === 'dispatch-workflow'" class="sub">
            {{ s.workflowName || s.workflowId }} · {{ s.gitRef }} → {{ s.environment }}
          </span>
          <span v-else class="sub">{{ s.label }}</span>
          <span class="status" data-testid="release-step-status">{{ statusLabel(s.status) }}</span>
          <button v-if="s.runUrl" type="button" class="link" @click="openLink(s.runUrl)">Run ↗</button>
          <span v-if="s.note" class="sub note">{{ s.note }}</span>
          <span class="btns">
            <button v-if="canRun(plan, s)" type="button" class="btn small" data-testid="release-run" @click="askRun(s)">Run</button>
            <button
              v-if="s.kind === 'dispatch-workflow' && s.status === 'running'"
              type="button"
              class="btn small"
              data-testid="release-check"
              @click="checkStatus(s)"
            >
              Check status
            </button>
            <template v-if="canMark(plan, s) && s.kind === 'manual'">
              <button
                type="button"
                class="btn small"
                data-testid="release-mark-done"
                @click="pending = { kind: 'mark', step: s, outcome: 'succeeded', link: '', note: '' }"
              >
                Mark done
              </button>
              <button
                type="button"
                class="btn small"
                data-testid="release-mark-failed"
                @click="pending = { kind: 'mark', step: s, outcome: 'failed', link: '', note: '' }"
              >
                Mark failed
              </button>
            </template>
            <button v-if="canSkip(s)" type="button" class="btn small" data-testid="release-skip" @click="pending = { kind: 'skip', step: s }">
              Skip
            </button>
            <button
              v-if="s.status === 'failed' || s.status === 'skipped'"
              type="button"
              class="btn small"
              data-testid="release-reset"
              @click="retry(s)"
            >
              Reset
            </button>
          </span>
        </div>
      </div>
    </div>

    <div v-if="pending && plan" class="confirm" role="dialog" data-testid="release-confirm">
      <template v-if="pending.kind === 'run'">
        <p data-testid="release-confirm-text">{{ pending.text }}</p>
        <label v-if="pending.production" class="prod">
          <input v-model="pending.approved" type="checkbox" data-testid="release-approve-prod" />
          I approve this production deployment
        </label>
      </template>
      <p v-else-if="pending.kind === 'skip'" data-testid="release-confirm-text">
        Skip {{ repoName(pending.step.repoId) }}? Later steps will unlock without it.
      </p>
      <template v-else>
        <p data-testid="release-confirm-text">
          Mark {{ repoName(pending.step.repoId) }} as {{ pending.outcome === 'succeeded' ? 'done' : 'failed' }}
        </p>
        <input v-model="pending.link" class="input" placeholder="Link (https://…, optional)" data-testid="release-mark-link" />
        <input v-model="pending.note" class="input" placeholder="Note (optional)" />
      </template>
      <div class="actions">
        <button
          type="button"
          class="btn primary"
          data-testid="release-confirm-ok"
          :disabled="busy || (pending.kind === 'run' && pending.production && !pending.approved)"
          @click="confirmPending"
        >
          Confirm
        </button>
        <button type="button" class="btn" data-testid="release-confirm-cancel" @click="pending = null">Cancel</button>
      </div>
    </div>
  </section>
</template>

<style scoped>
.rel {
  display: flex;
  flex-direction: column;
  gap: 8px;
}
header,
.plan-head,
.actions,
.draft,
.step {
  display: flex;
  align-items: center;
  gap: 8px;
  flex-wrap: wrap;
}
h3 {
  margin: 0;
  font-size: 14px;
  font-weight: 600;
}
.sub {
  font-size: 12px;
  color: var(--text-muted);
}
.err {
  margin: 0;
  font-size: 12px;
  color: var(--status-failed);
}
.btn {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: inherit;
  font: inherit;
  font-size: 12px;
  padding: 3px 10px;
  cursor: pointer;
}
header .btn {
  margin-left: auto;
}
.btn.small {
  padding: 1px 8px;
  font-size: 11.5px;
}
.btn.primary {
  background: var(--accent, var(--bg-hover));
}
.input {
  border: 1px solid var(--border-subtle);
  border-radius: 6px;
  background: var(--bg-surface);
  color: inherit;
  font: inherit;
  font-size: 12px;
  padding: 3px 8px;
}
.input.short {
  width: 110px;
}
.builder,
.plan,
.confirm {
  display: flex;
  flex-direction: column;
  gap: 8px;
  padding: 10px 14px;
  border: 1px solid var(--border-subtle);
  border-radius: 10px;
  background: var(--bg-surface);
}
.inc {
  min-width: 120px;
  font-size: 13px;
}
.layer-head {
  font-size: 12px;
  font-weight: 600;
  color: var(--text-secondary);
}
.locked {
  margin-left: 8px;
  font-weight: 400;
  color: var(--text-muted);
}
.step {
  font-size: 13px;
  padding-left: 8px;
}
.status {
  font-size: 12px;
}
.btns {
  margin-left: auto;
  display: flex;
  gap: 6px;
}
.link {
  border: none;
  background: transparent;
  color: var(--text-secondary);
  font: inherit;
  font-size: 12px;
  cursor: pointer;
}
.dot {
  width: 8px;
  height: 8px;
  border-radius: 50%;
  background: var(--status-ready);
}
.dot.running {
  background: var(--status-running);
}
.dot.succeeded {
  background: var(--status-completed);
}
.dot.failed {
  background: var(--status-failed);
}
.dot.skipped {
  background: var(--text-muted);
}
.prod {
  font-size: 12px;
}
.confirm p {
  margin: 0;
  font-size: 13px;
}
</style>
