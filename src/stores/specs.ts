import { defineStore } from 'pinia';
import { ref, shallowRef } from 'vue';
import {
  approvePlan,
  approveSpec,
  archiveSpec,
  createSpec,
  formatIpcError,
  getSpec,
  listSpecs,
  restoreSpec,
  setSpecClarification,
  transitionSpec,
} from '../ipc/client';
import type { ClarificationStatus, SpecDetail, SpecState, SpecSummary } from '../ipc/types';
import { useWorkspaceStore } from './workspace';

const PAGE = 100;

/**
 * Native specs of the current workspace (SC-04). The list holds summaries;
 * one spec's detail (file contents) is loaded on demand and kept shallow.
 * The editor draft lives in the view, not here.
 */
export const useSpecsStore = defineStore('specs', () => {
  const specs = ref<SpecSummary[]>([]);
  const total = ref(0);
  const nextOffset = ref<number | null>(null);
  const loading = ref(false);
  const error = ref<string | null>(null);
  const detail = shallowRef<SpecDetail | null>(null);
  const workspaceId = ref<string | null>(null);
  const query = ref('');
  const stateFilter = ref<SpecState | ''>('');

  function filter() {
    return {
      query: query.value.trim() || null,
      state: stateFilter.value || null,
      includeArchived: stateFilter.value === 'archived',
    };
  }

  async function load(): Promise<void> {
    const ws = useWorkspaceStore().activeGroupId;
    if (ws !== workspaceId.value) detail.value = null;
    workspaceId.value = ws;
    if (!ws) {
      specs.value = [];
      total.value = 0;
      nextOffset.value = null;
      return;
    }
    loading.value = true;
    try {
      const page = await listSpecs(ws, filter(), PAGE, 0);
      if (workspaceId.value !== ws) return;
      specs.value = page.specs;
      total.value = page.total;
      nextOffset.value = page.nextOffset;
      error.value = null;
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      loading.value = false;
    }
  }

  async function loadMore(): Promise<void> {
    const ws = workspaceId.value;
    const offset = nextOffset.value;
    if (!ws || offset === null || loading.value) return;
    loading.value = true;
    try {
      const page = await listSpecs(ws, filter(), PAGE, offset);
      const seen = new Set(specs.value.map((s) => s.id));
      specs.value = [...specs.value, ...page.specs.filter((s) => !seen.has(s.id))];
      total.value = page.total;
      nextOffset.value = page.nextOffset;
    } catch (err) {
      error.value = formatIpcError(err);
    } finally {
      loading.value = false;
    }
  }

  function put(d: SpecDetail): void {
    detail.value = d;
    const i = specs.value.findIndex((s) => s.id === d.id);
    if (i >= 0) {
      const next = [...specs.value];
      next[i] = d;
      specs.value = next;
    }
  }

  async function select(specId: string): Promise<void> {
    const ws = workspaceId.value;
    if (!ws) return;
    try {
      put(await getSpec(ws, specId));
      error.value = null;
    } catch (err) {
      error.value = formatIpcError(err);
    }
  }

  function clearSelection(): void {
    detail.value = null;
    void load();
  }

  async function create(homeRepoId: string, title: string): Promise<SpecDetail | null> {
    const ws = workspaceId.value ?? useWorkspaceStore().activeGroupId;
    if (!ws) return null;
    try {
      const d = await createSpec(ws, homeRepoId, title);
      workspaceId.value = ws;
      await load();
      detail.value = d;
      error.value = null;
      return d;
    } catch (err) {
      error.value = formatIpcError(err);
      return null;
    }
  }

  /** Runs a mutation of the selected spec; a stale revision reloads it. */
  async function mutate(op: (ws: string, d: SpecDetail) => Promise<SpecDetail>): Promise<boolean> {
    const ws = workspaceId.value;
    const d = detail.value;
    if (!ws || !d) return false;
    try {
      put(await op(ws, d));
      error.value = null;
      return true;
    } catch (err) {
      const code = (err as { code?: string } | null)?.code;
      if (code === 'CONFLICT') {
        await select(d.id);
        error.value = 'This specification changed since it was loaded; it has been reloaded.';
      } else {
        error.value = formatIpcError(err);
      }
      return false;
    }
  }

  const transition = (to: SpecState) => mutate((ws, d) => transitionSpec(ws, d.id, to, d.currentRevision));
  const archive = () => mutate((ws, d) => archiveSpec(ws, d.id, d.currentRevision));
  const restore = () => mutate((ws, d) => restoreSpec(ws, d.id, d.currentRevision));
  const setClarification = (key: string, answer: string | null, status: ClarificationStatus) =>
    mutate((ws, d) => setSpecClarification(ws, d.id, key, answer, status));
  /** Approvals carry the hash of the file as loaded; a change on disk is a conflict. */
  const approve = (expectedHash: string, note: string | null) =>
    mutate((ws, d) => approveSpec(ws, d.id, expectedHash, note));
  const approvePlanRevision = (expectedHash: string, note: string | null) =>
    mutate((ws, d) => approvePlan(ws, d.id, expectedHash, note));

  return {
    specs,
    total,
    nextOffset,
    loading,
    error,
    detail,
    workspaceId,
    query,
    stateFilter,
    load,
    loadMore,
    select,
    clearSelection,
    create,
    put,
    transition,
    archive,
    restore,
    setClarification,
    approve,
    approvePlanRevision,
  };
});
