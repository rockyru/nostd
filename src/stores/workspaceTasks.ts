import { defineStore } from 'pinia';
import { ref } from 'vue';
import {
  createOrchestration,
  deleteOrchestration,
  formatIpcError,
  listOrchestrations,
  releaseOrchestrationLayer,
  updateOrchestrationRepo,
} from '../ipc/client';
import type { AgentProviderId, Orchestration, OrchestrationRepo } from '../ipc/types';
import { repoTaskPrompt, scheduleLayers, type WorkspaceTaskRepoState } from '../utils/workspaceTask';
import { useAgentsStore } from './agents';
import { useWorkspaceStore } from './workspace';

/**
 * Workspace tasks (W8): one task fanned out to one isolated agent session per
 * repository, started layer by layer in dependency order.
 */
export const useWorkspaceTasksStore = defineStore('workspaceTasks', () => {
  const orchestrations = ref<Orchestration[]>([]);
  const error = ref<string | null>(null);
  /** Original (unredacted) task text for orchestrations started in this window. */
  const liveTasks = new Map<string, string>();
  /** Repositories whose start is in flight, to avoid double starts. */
  const starting = new Set<string>();

  function put(o: Orchestration): void {
    const i = orchestrations.value.findIndex((x) => x.id === o.id);
    orchestrations.value =
      i === -1
        ? [o, ...orchestrations.value]
        : orchestrations.value.map((x) => (x.id === o.id ? o : x));
  }

  /** Loads the workspace's tasks; sessions lost to a restart are marked failed. */
  async function load(): Promise<void> {
    const ws = useWorkspaceStore();
    const agents = useAgentsStore();
    const gid = ws.activeGroupId;
    if (!gid) {
      orchestrations.value = [];
      return;
    }
    try {
      const list = await listOrchestrations(gid);
      orchestrations.value = list;
      for (const o of list) {
        for (const r of o.repos) {
          const live = r.sessionId && agents.sessions.some((s) => s.id === r.sessionId);
          if (r.status === 'running' && !live && !starting.has(`${o.id}:${r.repoId}`)) {
            put(await updateOrchestrationRepo(o.id, r.repoId, 'failed'));
          }
        }
      }
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  /** Records the task (after the user confirmed the plan) and starts layer 0. */
  async function start(
    task: string,
    repoIds: string[],
    provider: AgentProviderId,
    profileId: string | null,
  ): Promise<Orchestration | null> {
    const ws = useWorkspaceStore();
    const gid = ws.activeGroupId;
    if (!gid) return null;
    try {
      error.value = null;
      const o = await createOrchestration(gid, task, provider, profileId, repoIds);
      liveTasks.set(o.id, task.trim());
      put(o);
      await advance(o.id);
      return o;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  /** Starts every repository whose layer is open. */
  async function advance(id: string): Promise<void> {
    const o = orchestrations.value.find((x) => x.id === id);
    if (!o) return;
    const { startable } = scheduleLayers(o.repos, o.releasedLayer);
    await Promise.all(startable.map((repoId) => startRepo(o, repoId)));
  }

  async function startRepo(o: Orchestration, repoId: string): Promise<void> {
    const key = `${o.id}:${repoId}`;
    if (starting.has(key)) return;
    starting.add(key);
    const ws = useWorkspaceStore();
    const agents = useAgentsStore();
    try {
      const group = ws.workspaceGroups.find((g) => g.id === o.groupId);
      const repo = group?.repos.find((r) => r.workspaceId === repoId);
      if (!group || !repo) {
        put(await updateOrchestrationRepo(o.id, repoId, 'failed'));
        return;
      }
      // Never auto-approve: forceAsk keeps the per-tool approval prompts.
      const summary = await agents.startAcpSession(o.provider, {
        repoId,
        isolate: true,
        forceAsk: true,
        profileId: o.profileId,
        focus: false,
      });
      if (!summary) {
        put(await updateOrchestrationRepo(o.id, repoId, 'failed'));
        await advance(o.id);
        return;
      }
      agents.renameSession(summary.id, `${repo.name}: ${firstLine(o.task)}`);
      put(await updateOrchestrationRepo(o.id, repoId, 'running', summary.id));
      const prompt = repoTaskPrompt(liveTasks.get(o.id) ?? o.task, repo, group.repos, group.name);
      void agents.sendPromptToSession(summary.id, prompt).then(async (ok) => {
        try {
          put(await updateOrchestrationRepo(o.id, repoId, ok ? 'done' : 'failed'));
          await advance(o.id);
        } catch (err) {
          error.value = formatIpcError(err);
        }
      });
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      starting.delete(key);
    }
  }

  /** "Continue anyway": opens the first held-back layer. */
  async function continueAnyway(id: string): Promise<void> {
    const o = orchestrations.value.find((x) => x.id === id);
    if (!o) return;
    const { blockedLayer } = scheduleLayers(o.repos, o.releasedLayer);
    if (blockedLayer === null) return;
    try {
      put(await releaseOrchestrationLayer(id, blockedLayer));
      await advance(id);
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  async function remove(id: string): Promise<void> {
    try {
      await deleteOrchestration(id);
      orchestrations.value = orchestrations.value.filter((x) => x.id !== id);
      liveTasks.delete(id);
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  /** Persisted status plus live "waiting for approval". */
  function repoState(r: OrchestrationRepo): WorkspaceTaskRepoState {
    const agents = useAgentsStore();
    if (
      r.status === 'running' &&
      r.sessionId &&
      agents.pendingPermissions.some((p) => p.sessionId === r.sessionId)
    ) {
      return 'waiting';
    }
    return r.status;
  }

  return { orchestrations, error, load, start, advance, continueAnyway, remove, repoState };
});

function firstLine(text: string): string {
  const line = text.split('\n')[0].trim();
  return line.length > 60 ? `${line.slice(0, 57)}…` : line;
}
