import { computed, ref } from 'vue';
import { defineStore } from 'pinia';
import {
  cicdListDeploymentHistory,
  cicdRecordRollback,
  formatIpcError,
  githubAuthStatus,
  githubCancelRequest,
  githubClearRepoBinding,
  githubDetectWorkspaceRepo,
  githubDispatchWorkflow,
  githubGetJobLogs,
  githubGetRepo,
  githubGetRepoBinding,
  githubListDeployments,
  githubListEnvironments,
  githubListPulls,
  githubListRunJobs,
  githubListWorkflowRuns,
  githubListWorkflows,
  githubRerunWorkflow,
  githubSetRepoBinding,
} from '../ipc/client';
import type {
  DeploymentRecord,
  GitHubAuthStatus,
  GitHubDeployment,
  GitHubEnvironment,
  GitHubJobLogs,
  GitHubPullRequest,
  GitHubRateLimitInfo,
  GitHubRepoSlug,
  GitHubRepoSummary,
  GitHubWorkflowDef,
  GitHubWorkflowJob,
  GitHubWorkflowRun,
  RepositoryBinding,
} from '../ipc/types';

export type GitHubTab = 'pulls' | 'actions' | 'deployments';

export const useGitHubStore = defineStore('github', () => {
  const authStatus = ref<GitHubAuthStatus | null>(null);
  const binding = ref<RepositoryBinding | null>(null);
  const detectedSlug = ref<GitHubRepoSlug | null>(null);
  const repoSummary = ref<GitHubRepoSummary | null>(null);
  const repoEtag = ref<string | null>(null);

  const pulls = ref<GitHubPullRequest[]>([]);
  const pullsState = ref<'open' | 'closed' | 'all'>('all');
  const pullsPage = ref(1);
  const pullsNextPage = ref<number | null>(null);
  const pullsEtag = ref<string | null>(null);

  const runs = ref<GitHubWorkflowRun[]>([]);
  const runsPage = ref(1);
  const runsNextPage = ref<number | null>(null);
  const runsEtag = ref<string | null>(null);

  const selectedRunId = ref<number | null>(null);
  const jobs = ref<GitHubWorkflowJob[]>([]);
  const selectedJobId = ref<number | null>(null);
  const jobLogs = ref<GitHubJobLogs | null>(null);

  const workflows = ref<GitHubWorkflowDef[]>([]);
  const environments = ref<GitHubEnvironment[]>([]);
  const deployments = ref<GitHubDeployment[]>([]);
  const deploymentHistory = ref<DeploymentRecord[]>([]);

  const rateLimit = ref<GitHubRateLimitInfo | null>(null);
  const showDashboard = ref(false);
  const activeTab = ref<GitHubTab>('pulls');

  const loading = ref(false);
  const activeRequestId = ref<string | null>(null);
  const error = ref<string | null>(null);
  const authRequired = ref(false);
  const rateLimited = ref(false);

  let reqSeq = 0;

  const repoSlug = computed(() =>
    binding.value ? `${binding.value.owner}/${binding.value.repo}` : null,
  );

  function nextRequestId(prefix: string): string {
    reqSeq += 1;
    const id = `${prefix}-${Date.now()}-${reqSeq}`;
    activeRequestId.value = id;
    return id;
  }

  function clearError(): void {
    error.value = null;
    authRequired.value = false;
    rateLimited.value = false;
  }

  function handleError(err: unknown): void {
    const msg = formatIpcError(err);
    if (msg.includes('[CANCELED]')) {
      error.value = 'Request canceled.';
      return;
    }
    if (msg.includes('[GITHUB_AUTH_REQUIRED]')) {
      authRequired.value = true;
    }
    if (msg.includes('[GITHUB_RATE_LIMITED]')) {
      rateLimited.value = true;
    }
    error.value = msg;
  }

  function resetRepoData(): void {
    repoSummary.value = null;
    repoEtag.value = null;
    pulls.value = [];
    pullsPage.value = 1;
    pullsNextPage.value = null;
    pullsEtag.value = null;
    runs.value = [];
    runsPage.value = 1;
    runsNextPage.value = null;
    runsEtag.value = null;
    selectedRunId.value = null;
    jobs.value = [];
    selectedJobId.value = null;
    jobLogs.value = null;
  }

  async function refreshAuthStatus(): Promise<void> {
    const reqId = nextRequestId('auth');
    try {
      clearError();
      loading.value = true;
      authStatus.value = await githubAuthStatus(reqId);
      if (!authStatus.value.authenticated) {
        authRequired.value = true;
      }
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function loadWorkspaceBinding(): Promise<void> {
    try {
      clearError();
      const [existing, detected] = await Promise.all([
        githubGetRepoBinding(),
        githubDetectWorkspaceRepo(),
      ]);
      detectedSlug.value = detected;
      if (existing) {
        binding.value = existing;
      } else if (detected) {
        binding.value = await githubSetRepoBinding(detected.owner, detected.repo, 'detected');
      } else {
        binding.value = null;
      }
    } catch (err) {
      handleError(err);
    }
  }

  async function bindRepository(owner: string, repo: string): Promise<boolean> {
    try {
      clearError();
      const saved = await githubSetRepoBinding(owner.trim(), repo.trim(), 'manual');
      binding.value = saved;
      resetRepoData();
      await refreshAll();
      return true;
    } catch (err) {
      handleError(err);
      return false;
    }
  }

  async function clearBinding(): Promise<void> {
    try {
      clearError();
      await githubClearRepoBinding();
      binding.value = null;
      resetRepoData();
    } catch (err) {
      handleError(err);
    }
  }

  async function fetchRepoSummary(): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    const reqId = nextRequestId('repo');
    try {
      const res = await githubGetRepo(slug, repoEtag.value, reqId);
      rateLimit.value = res.rateLimit;
      if (res.etag) repoEtag.value = res.etag;
      if (!res.notModified && res.data) {
        repoSummary.value = res.data;
      }
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
    }
  }

  async function fetchPulls(page = 1, append = false): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    const reqId = nextRequestId('pulls');
    try {
      clearError();
      loading.value = true;
      const ifNoneMatch = page === 1 && !append ? pullsEtag.value : null;
      const res = await githubListPulls(slug, pullsState.value, page, 25, ifNoneMatch, reqId);
      rateLimit.value = res.rateLimit;
      if (page === 1 && !append && res.etag) {
        pullsEtag.value = res.etag;
      }
      if (!res.notModified && res.data) {
        pulls.value = append ? [...pulls.value, ...res.data] : res.data;
        pullsPage.value = page;
        pullsNextPage.value = res.nextPage;
      }
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function setPullsFilter(stateFilter: 'open' | 'closed' | 'all'): Promise<void> {
    pullsState.value = stateFilter;
    pullsEtag.value = null;
    await fetchPulls(1, false);
  }

  async function fetchWorkflowRuns(page = 1, append = false): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    const reqId = nextRequestId('runs');
    try {
      clearError();
      loading.value = true;
      const ifNoneMatch = page === 1 && !append ? runsEtag.value : null;
      const res = await githubListWorkflowRuns(slug, page, 25, ifNoneMatch, reqId);
      rateLimit.value = res.rateLimit;
      if (page === 1 && !append && res.etag) {
        runsEtag.value = res.etag;
      }
      if (!res.notModified && res.data) {
        runs.value = append ? [...runs.value, ...res.data] : res.data;
        runsPage.value = page;
        runsNextPage.value = res.nextPage;
      }
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function selectRun(runId: number): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    selectedRunId.value = runId;
    selectedJobId.value = null;
    jobLogs.value = null;
    const reqId = nextRequestId('jobs');
    try {
      clearError();
      loading.value = true;
      const res = await githubListRunJobs(slug, runId, null, reqId);
      rateLimit.value = res.rateLimit;
      jobs.value = res.data ?? [];
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function loadJobLogs(jobId: number): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    selectedJobId.value = jobId;
    const reqId = nextRequestId('logs');
    try {
      clearError();
      loading.value = true;
      jobLogs.value = await githubGetJobLogs(slug, jobId, undefined, reqId);
    } catch (err) {
      handleError(err);
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function fetchCiCdOverview(): Promise<void> {
    const slug = repoSlug.value;
    if (!slug) return;
    try {
      clearError();
      const [wfRes, envRes, depRes, hist] = await Promise.all([
        githubListWorkflows(slug),
        githubListEnvironments(slug),
        githubListDeployments(slug, null, 1, 25),
        cicdListDeploymentHistory(50),
      ]);
      workflows.value = wfRes.data ?? [];
      environments.value = envRes.data ?? [];
      deployments.value = depRes.data ?? [];
      deploymentHistory.value = hist;
    } catch (err) {
      handleError(err);
    }
  }

  async function dispatchWorkflow(params: {
    workflowId: string;
    gitRef: string;
    environment: string;
    approvedProduction: boolean;
    serverId?: string | null;
    notes?: string | null;
  }): Promise<DeploymentRecord | null> {
    const slug = repoSlug.value;
    if (!slug) return null;
    if (params.environment.trim().toLowerCase() === 'production' && !params.approvedProduction) {
      error.value = 'Explicit production approval is required before dispatching production.';
      return null;
    }
    const reqId = nextRequestId('dispatch');
    try {
      clearError();
      loading.value = true;
      const rec = await githubDispatchWorkflow({
        slug,
        workflowId: params.workflowId,
        gitRef: params.gitRef,
        environment: params.environment,
        approvedProduction: params.approvedProduction,
        serverId: params.serverId,
        notes: params.notes,
        requestId: reqId,
      });
      deploymentHistory.value = [rec, ...deploymentHistory.value];
      await fetchWorkflowRuns(1, false);
      return rec;
    } catch (err) {
      handleError(err);
      return null;
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function rerunWorkflow(runId: number, failedOnly: boolean): Promise<boolean> {
    const slug = repoSlug.value;
    if (!slug) return false;
    const reqId = nextRequestId('rerun');
    try {
      clearError();
      loading.value = true;
      await githubRerunWorkflow(slug, runId, failedOnly, reqId);
      await fetchWorkflowRuns(1, false);
      return true;
    } catch (err) {
      handleError(err);
      return false;
    } finally {
      if (activeRequestId.value === reqId) activeRequestId.value = null;
      loading.value = false;
    }
  }

  async function recordRollback(params: {
    environment: string;
    targetRef: string;
    approvedProduction: boolean;
    serverId?: string | null;
    notes?: string | null;
  }): Promise<DeploymentRecord | null> {
    const slug = repoSlug.value;
    if (!slug) return null;
    if (params.environment.trim().toLowerCase() === 'production' && !params.approvedProduction) {
      error.value = 'Explicit production approval is required before rolling back production.';
      return null;
    }
    try {
      clearError();
      const rec = await cicdRecordRollback({
        repoSlug: slug,
        environment: params.environment,
        targetRef: params.targetRef,
        approvedProduction: params.approvedProduction,
        serverId: params.serverId,
        notes: params.notes,
      });
      deploymentHistory.value = [rec, ...deploymentHistory.value];
      return rec;
    } catch (err) {
      handleError(err);
      return null;
    }
  }

  async function refreshAll(): Promise<void> {
    if (!repoSlug.value) return;
    loading.value = true;
    try {
      await fetchRepoSummary();
      await Promise.all([fetchPulls(1, false), fetchWorkflowRuns(1, false), fetchCiCdOverview()]);
    } finally {
      loading.value = false;
    }
  }

  async function cancelActiveRequest(): Promise<void> {
    const id = activeRequestId.value;
    if (!id) return;
    try {
      await githubCancelRequest(id);
    } catch {
      // Ignore cancellation errors if already completed.
    } finally {
      if (activeRequestId.value === id) activeRequestId.value = null;
      loading.value = false;
    }
  }

  function openDashboard(tab?: GitHubTab): void {
    if (tab) activeTab.value = tab;
    showDashboard.value = true;
  }

  function closeDashboard(): void {
    showDashboard.value = false;
  }

  return {
    authStatus,
    binding,
    detectedSlug,
    repoSlug,
    repoSummary,
    pulls,
    pullsState,
    pullsPage,
    pullsNextPage,
    runs,
    runsPage,
    runsNextPage,
    selectedRunId,
    jobs,
    selectedJobId,
    jobLogs,
    workflows,
    environments,
    deployments,
    deploymentHistory,
    rateLimit,
    showDashboard,
    activeTab,
    loading,
    activeRequestId,
    error,
    authRequired,
    rateLimited,
    clearError,
    refreshAuthStatus,
    loadWorkspaceBinding,
    bindRepository,
    clearBinding,
    fetchRepoSummary,
    fetchPulls,
    setPullsFilter,
    fetchWorkflowRuns,
    selectRun,
    loadJobLogs,
    fetchCiCdOverview,
    dispatchWorkflow,
    rerunWorkflow,
    recordRollback,
    refreshAll,
    cancelActiveRequest,
    openDashboard,
    closeDashboard,
  };
});
