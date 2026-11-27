import { ref } from 'vue';
import { defineStore } from 'pinia';
import { formatIpcError, githubListPullFiles } from '../ipc/client';
import type { GitHubPullFile } from '../ipc/types';

/** Modules shown in the Ops workspace; the Ops sidebar selects one. */
export type OpsModule =
  | 'overview'
  | 'pulls'
  | 'actions'
  | 'deployments'
  | 'environments'
  | 'servers'
  | 'github';

const INSPECTOR_WIDTH_KEY = 'nostd:opsInspectorWidth:v1';

function loadInspectorWidth(): number {
  try {
    const n = Number(localStorage.getItem(INSPECTOR_WIDTH_KEY));
    if (Number.isFinite(n) && n >= 280 && n <= 640) return n;
  } catch {
    // Non-fatal in headless tests
  }
  return 360;
}

export const useOpsStore = defineStore('ops', () => {
  const module = ref<OpsModule>('overview');
  const selectedPullNumber = ref<number | null>(null);
  /** Restricts the Actions list to one branch (set from a PR's "Inspect checks"). */
  const runsBranchFilter = ref<string | null>(null);
  const pullFiles = ref<Record<number, GitHubPullFile[] | undefined>>({});
  const pullFilesLoading = ref<number | null>(null);
  const pullFilesError = ref<string | null>(null);
  const inspectorWidth = ref<number>(loadInspectorWidth());
  /** Shows the "add server" form in the Servers module. */
  const serverFormOpen = ref(false);

  function openModule(next: OpsModule): void {
    module.value = next;
    if (next !== 'actions') runsBranchFilter.value = null;
  }

  function selectPull(number: number | null): void {
    selectedPullNumber.value = number;
    pullFilesError.value = null;
  }

  function showRunsForBranch(branch: string): void {
    module.value = 'actions';
    runsBranchFilter.value = branch;
  }

  function setInspectorWidth(width: number): void {
    inspectorWidth.value = Math.max(280, Math.min(640, Math.round(width)));
    try {
      localStorage.setItem(INSPECTOR_WIDTH_KEY, String(inspectorWidth.value));
    } catch {
      // Non-fatal in headless tests
    }
  }

  async function loadPullFiles(slug: string, number: number, force = false): Promise<void> {
    if (!force && pullFiles.value[number]) return;
    pullFilesLoading.value = number;
    pullFilesError.value = null;
    try {
      const res = await githubListPullFiles(slug, number);
      pullFiles.value = { ...pullFiles.value, [number]: res.data ?? [] };
    } catch (err) {
      pullFilesError.value = formatIpcError(err);
    } finally {
      if (pullFilesLoading.value === number) pullFilesLoading.value = null;
    }
  }

  function reset(): void {
    selectedPullNumber.value = null;
    runsBranchFilter.value = null;
    pullFiles.value = {};
    pullFilesError.value = null;
  }

  return {
    module,
    selectedPullNumber,
    runsBranchFilter,
    pullFiles,
    pullFilesLoading,
    pullFilesError,
    inspectorWidth,
    serverFormOpen,
    openModule,
    selectPull,
    showRunsForBranch,
    setInspectorWidth,
    loadPullFiles,
    reset,
  };
});
