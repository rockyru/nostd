import { invoke } from '@tauri-apps/api/core';
import { listen, type UnlistenFn } from '@tauri-apps/api/event';
import { open } from '@tauri-apps/plugin-dialog';
import type {
  RemoteDevice,
  RemotePairingTicket,
  RemotePermissionAnsweredEvent,
  RemotePromptEvent,
  RemoteScope,
  RemoteStatus,
  ApprovalRecord,
  PlanView,
  StageRun,
  TaskGates,
  WorkflowMode,
  ClarificationStatus,
  SpecDetail,
  SpecExport,
  SpecFileKind,
  SpecListFilter,
  SpecPage,
  SpecState,
  MediaFile,
  ReviewReport,
  ReviewRequest,
  ReviewRequestInput,
  RepoGitHubSlug,
  AgentAccountProfile,
  AgentConversationSummary,
  ResumedConversation,
  AgentPromptResult,
  AgentProviderId,
  AgentSessionDetail,
  AgentSessionSummary,
  AgentSessionEnvironment,
  AppErrorPayload,
  AppSettings,
  DeploymentRecord,
  DiagnosticAttachment,
  PromptAttachment,
  DiagnosticSourceKind,
  DirEntry,
  ExtensionRecord,
  ExternalEditorId,
  ExternalEditorInfo,
  FileContent,
  GitBranchInfo,
  GitFileDiff,
  GitHubApiResult,
  GitHubAuthStatus,
  GitHubDeployment,
  GitHubEnvironment,
  GitHubJobLogs,
  GitHubPullRequest,
  GitHubPullFile,
  GitHubRepoSlug,
  GitHubRepoSummary,
  GitHubWorkflowDef,
  GitHubWorkflowJob,
  GitHubWorkflowRun,
  GitStatusSummary,
  GitWorktreeInfo,
  RepoWorktreeInfo,
  HostVerificationResult,
  InfraActionOutcome,
  InfraActionRequest,
  InfraAuditRecord,
  InfraSnapshot,
  LinuxMetricsSnapshot,
  LspDiagnostic,
  LspServerStatus,
  LspSessionInfo,
  OllamaConfigStatus,
  PendingPermissionItem,
  PermissionDecision,
  PersistedTab,
  ProjectConfigSummary,
  ProposedFixPlan,
  ProviderDescriptor,
  ProviderKeyStatus,
  PtyDataPayload,
  PtyExitPayload,
  RemoteReconnectCheck,
  RepositoryBinding,
  RuntimeBudgetSnapshot,
  SaveResult,
  SearchResponse,
  ServerProfile,
  ServerProfileInput,
  SftpEntry,
  SftpTransferResult,
  WorkspaceFsEventPayload,
  WorkspaceInfo,
  WorkspaceGroup,
  WorkspaceGroupRepoUpdate,
  WorkspaceExportResult,
  WorkspaceImportPreview,
  WorkspaceTemplate,
  TemplateLocation,
  DependencyOrder,
  RepoScope,
  ResolvedScope,
  Orchestration,
  TaskDetail,
  TaskPage,
  TaskRunFinishInput,
  TaskRunStartInput,
  TaskState,
  ReleasePlan,
  ReleaseStepInput,
  ReleaseStepStatus,
  OrchestrationRepoStatus,
  WorkspaceRecord,
  WorkspaceSessionState,
} from './types';

export async function pickWorkspaceFolder(): Promise<string | null> {
  const selected = await open({
    directory: true,
    multiple: false,
    title: 'Open Project Folder',
  });
  return typeof selected === 'string' ? selected : null;
}

export async function openWorkspace(path: string): Promise<WorkspaceInfo> {
  return invoke<WorkspaceInfo>('open_workspace', { path });
}

export async function getWorkspace(): Promise<WorkspaceInfo | null> {
  return invoke<WorkspaceInfo | null>('get_workspace');
}

export async function listDirectory(relativePath?: string): Promise<DirEntry[]> {
  return invoke<DirEntry[]>('list_directory', {
    relativePath: relativePath ?? null,
  });
}

export async function readFile(relativePath: string): Promise<FileContent> {
  return invoke<FileContent>('read_file', { relativePath });
}

/** Image or PDF in the workspace, base64-encoded (allowlisted types only). */
export async function readMediaFile(relativePath: string): Promise<MediaFile> {
  return invoke<MediaFile>('read_media_file', { relativePath });
}

/** Opens a workspace `.html`/`.htm` file in the default browser. */
export async function openHtmlInBrowser(relativePath: string): Promise<void> {
  return invoke<void>('open_html_in_browser', { relativePath });
}

/**
 * Read-only file access in an agent session's folder (its repository or
 * isolated worktree). The backend accepts only allowed session folders.
 */
export async function agentReadFile(workdir: string, relativePath: string): Promise<FileContent> {
  return invoke<FileContent>('agent_read_file', { workdir, relativePath });
}

/** Git status of an agent session's folder (repository or worktree). */
export async function agentGitStatus(workdir: string): Promise<GitStatusSummary> {
  return invoke<GitStatusSummary>('agent_git_status', { workdir });
}

/** Diff of one file in an agent session's folder. */
export async function agentGitFileDiff(
  workdir: string,
  relativePath: string,
  staged: boolean,
): Promise<GitFileDiff> {
  return invoke<GitFileDiff>('agent_git_file_diff', { workdir, relativePath, staged });
}

export async function agentReadMediaFile(workdir: string, relativePath: string): Promise<MediaFile> {
  return invoke<MediaFile>('agent_read_media_file', { workdir, relativePath });
}

export async function agentOpenHtmlInBrowser(workdir: string, relativePath: string): Promise<void> {
  return invoke<void>('agent_open_html_in_browser', { workdir, relativePath });
}

/** The machine-readable code of an IPC error, when it has one. */
export function ipcErrorCode(err: unknown): string | null {
  if (typeof err === 'object' && err !== null && 'code' in err) {
    const code = (err as { code: unknown }).code;
    return typeof code === 'string' ? code : null;
  }
  return null;
}

export async function writeFile(
  relativePath: string,
  content: string,
  expectedModifiedMs?: number | null,
  force?: boolean,
): Promise<SaveResult> {
  return invoke<SaveResult>('write_file', {
    relativePath,
    content,
    expectedModifiedMs: expectedModifiedMs ?? null,
    force: force ?? null,
  });
}

export async function createDirectory(relativePath: string): Promise<string> {
  return invoke<string>('create_directory', { relativePath });
}

export async function deleteEntry(relativePath: string): Promise<void> {
  await invoke('delete_entry', { relativePath });
}

export async function listRecentWorkspaces(): Promise<WorkspaceRecord[]> {
  return invoke<WorkspaceRecord[]>('list_recent_workspaces');
}

export async function setWorkspacePinned(
  workspaceId: string,
  pinned: boolean,
): Promise<WorkspaceRecord> {
  return invoke<WorkspaceRecord>('set_workspace_pinned', { workspaceId, pinned });
}

export async function removeRecentWorkspace(workspaceId: string): Promise<void> {
  return invoke<void>('remove_recent_workspace', { workspaceId });
}

export async function listWorkspaceGroups(): Promise<WorkspaceGroup[]> {
  return invoke<WorkspaceGroup[]>('workspace_group_list');
}

export async function createWorkspaceGroup(name: string): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_create', { name });
}

export async function renameWorkspaceGroup(groupId: string, name: string): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_rename', { groupId, name });
}

export async function deleteWorkspaceGroup(groupId: string): Promise<void> {
  return invoke<void>('workspace_group_delete', { groupId });
}

export async function addRepoToWorkspaceGroup(groupId: string, path: string): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_add_repo', { groupId, path });
}

export async function removeRepoFromWorkspaceGroup(
  groupId: string,
  workspaceId: string,
): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_remove_repo', { groupId, workspaceId });
}

export async function updateWorkspaceGroupRepo(
  groupId: string,
  workspaceId: string,
  update: WorkspaceGroupRepoUpdate,
): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_update_repo', { groupId, workspaceId, update });
}

export async function workspaceGroupDependencyOrder(groupId: string): Promise<DependencyOrder> {
  return invoke<DependencyOrder>('workspace_group_dependency_order', { groupId });
}

/** Read-only: validates a repository scope and returns its resolved repositories. */
export async function workspaceScopeResolve(scope: RepoScope): Promise<ResolvedScope> {
  return invoke<ResolvedScope>('workspace_scope_resolve', { scope });
}

export async function listTasks(
  workspaceId: string,
  taskState: TaskState | null = null,
  limit: number | null = null,
  offset: number | null = null,
): Promise<TaskPage> {
  return invoke<TaskPage>('task_list', { workspaceId, taskState, limit, offset });
}

export async function getTask(workspaceId: string, taskId: string): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_get', { workspaceId, taskId });
}

export async function createTask(scope: RepoScope, title: string, description: string): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_create', { input: { scope, title, description } });
}

export async function updateTask(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  title: string | null,
  description: string | null,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_update', { workspaceId, taskId, expectedRevision, title, description });
}

export async function transitionTask(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  to: TaskState,
  reason: string | null = null,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_transition', { workspaceId, taskId, expectedRevision, to, reason });
}

export async function setTaskDependencies(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  prerequisiteIds: string[],
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_set_dependencies', {
    workspaceId,
    taskId,
    expectedRevision,
    prerequisiteIds,
  });
}

export async function archiveTask(workspaceId: string, taskId: string, expectedRevision: number): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_archive', { workspaceId, taskId, expectedRevision });
}

export async function startTaskRun(input: TaskRunStartInput): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_run_start', { input });
}

export async function finishTaskRun(input: TaskRunFinishInput): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_run_finish', { input });
}

export async function pickFolder(title: string, defaultPath?: string): Promise<string | null> {
  const selected = await open({ directory: true, multiple: false, title, defaultPath });
  return typeof selected === 'string' ? selected : null;
}

export async function pickWorkspaceFile(): Promise<string | null> {
  const selected = await open({
    directory: false,
    multiple: false,
    title: 'Import workspace.json',
    filters: [{ name: 'Workspace', extensions: ['json'] }],
  });
  return typeof selected === 'string' ? selected : null;
}

export async function exportWorkspace(groupId: string, parentDir: string): Promise<WorkspaceExportResult> {
  return invoke<WorkspaceExportResult>('workspace_export', { groupId, parentDir });
}

export async function previewWorkspaceImport(filePath: string): Promise<WorkspaceImportPreview> {
  return invoke<WorkspaceImportPreview>('workspace_import_preview', { filePath });
}

export async function applyWorkspaceImport(filePath: string, name: string | null): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_import_apply', { filePath, name });
}

export async function saveWorkspaceTemplate(groupId: string, name: string): Promise<WorkspaceTemplate> {
  return invoke<WorkspaceTemplate>('workspace_template_save', { groupId, name });
}

export async function listWorkspaceTemplates(): Promise<WorkspaceTemplate[]> {
  return invoke<WorkspaceTemplate[]>('workspace_template_list');
}

export async function deleteWorkspaceTemplate(templateId: string): Promise<void> {
  return invoke<void>('workspace_template_delete', { templateId });
}

export async function instantiateWorkspaceTemplate(
  templateId: string,
  name: string,
  locations: TemplateLocation[],
): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_template_instantiate', { templateId, name, locations });
}

export async function createOrchestration(
  groupId: string,
  task: string,
  provider: AgentProviderId,
  profileId: string | null,
  repoIds: string[],
  /** Runs this SC-02 task (SC-12): gates apply, each session records a task run. */
  taskId: string | null = null,
): Promise<Orchestration> {
  return invoke<Orchestration>('workspace_orchestration_create', {
    groupId,
    task,
    provider,
    profileId,
    repoIds,
    taskId,
  });
}

/** Puts a failed repository back to pending so it starts again (SC-12). */
export async function retryOrchestrationRepo(orchestrationId: string, repoId: string): Promise<Orchestration> {
  return invoke<Orchestration>('workspace_orchestration_retry_repo', { orchestrationId, repoId });
}

/** Takes one of a task's repositories out of scope (reason) or back in (null), SC-12. */
export async function taskRepoSetScope(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  repoId: string,
  outOfScopeReason: string | null,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_repo_set_scope', {
    workspaceId,
    taskId,
    expectedRevision,
    repoId,
    outOfScopeReason,
  });
}

export async function listOrchestrations(groupId: string): Promise<Orchestration[]> {
  return invoke<Orchestration[]>('workspace_orchestration_list', { groupId });
}

export async function updateOrchestrationRepo(
  orchestrationId: string,
  repoId: string,
  status: OrchestrationRepoStatus,
  sessionId: string | null = null,
): Promise<Orchestration> {
  return invoke<Orchestration>('workspace_orchestration_update_repo', {
    orchestrationId,
    repoId,
    status,
    sessionId,
  });
}

export async function releaseOrchestrationLayer(
  orchestrationId: string,
  layer: number,
): Promise<Orchestration> {
  return invoke<Orchestration>('workspace_orchestration_release_layer', { orchestrationId, layer });
}

export async function deleteOrchestration(orchestrationId: string): Promise<void> {
  await invoke('workspace_orchestration_delete', { orchestrationId });
}

export async function createReleasePlan(
  groupId: string,
  name: string,
  steps: ReleaseStepInput[],
): Promise<ReleasePlan> {
  return invoke<ReleasePlan>('workspace_release_create', { groupId, name, steps });
}

export async function listReleasePlans(groupId: string): Promise<ReleasePlan[]> {
  return invoke<ReleasePlan[]>('workspace_release_list', { groupId });
}

/** Dispatches one confirmed, unlocked release step (the backend re-checks the gate). */
export async function runReleaseStep(
  planId: string,
  repoId: string,
  approvedProduction: boolean,
): Promise<ReleasePlan> {
  return invoke<ReleasePlan>('workspace_release_run_step', {
    planId,
    repoId,
    confirmed: true,
    approvedProduction,
  });
}

export async function updateReleaseStep(
  planId: string,
  repoId: string,
  status: ReleaseStepStatus,
  extra: { runId?: number | null; runUrl?: string | null; note?: string | null } = {},
): Promise<ReleasePlan> {
  return invoke<ReleasePlan>('workspace_release_update_step', {
    planId,
    repoId,
    status,
    runId: extra.runId ?? null,
    runUrl: extra.runUrl ?? null,
    note: extra.note ?? null,
  });
}

export async function deleteReleasePlan(planId: string): Promise<void> {
  await invoke('workspace_release_delete', { planId });
}

export async function activateWorkspaceGroup(
  groupId: string,
  workspaceId: string | null = null,
): Promise<WorkspaceGroup> {
  return invoke<WorkspaceGroup>('workspace_group_activate', { groupId, workspaceId });
}

export async function repoListDirectory(
  workspaceId: string,
  relativePath = '',
): Promise<DirEntry[]> {
  return invoke<DirEntry[]>('repo_list_directory', { workspaceId, relativePath });
}

export async function repoSearch(
  workspaceId: string,
  query: string,
  caseSensitive: boolean,
  maxResults = 150,
): Promise<SearchResponse> {
  return invoke<SearchResponse>('repo_search', { workspaceId, query, caseSensitive, maxResults });
}

export async function repoGitStatus(workspaceId: string): Promise<GitStatusSummary> {
  return invoke<GitStatusSummary>('repo_git_status', { workspaceId });
}

/** GitHub `owner/repo` of a workspace repository (saved binding, else its `origin`). */
export async function repoGithubSlug(workspaceId: string): Promise<RepoGitHubSlug> {
  return invoke<RepoGitHubSlug>('repo_github_slug', { workspaceId });
}

/** Worktrees of a workspace repository (`null` = the focused folder). */
export async function repoWorktrees(workspaceId: string | null): Promise<RepoWorktreeInfo[]> {
  return invoke<RepoWorktreeInfo[]>('repo_worktrees', { workspaceId });
}

/** Removes a clean, unused agent worktree; the backend refuses anything else. */
export async function repoWorktreeRemove(
  workspaceId: string | null,
  worktreePath: string,
): Promise<void> {
  return invoke<void>('repo_worktree_remove', { workspaceId, worktreePath });
}

export async function loadWorkspaceSession(
  canonicalPath: string,
): Promise<WorkspaceSessionState | null> {
  return invoke<WorkspaceSessionState | null>('load_workspace_session', { canonicalPath });
}

export async function saveOpenTabs(workspaceId: string, tabs: PersistedTab[]): Promise<void> {
  return invoke<void>('save_open_tabs', { workspaceId, tabs });
}

export async function saveDirtyBuffer(
  workspaceId: string,
  relativePath: string,
  content: string,
  baseModifiedMs: number | null,
): Promise<void> {
  return invoke<void>('save_dirty_buffer', {
    workspaceId,
    relativePath,
    content,
    baseModifiedMs,
  });
}

export async function clearDirtyBuffer(
  workspaceId: string,
  relativePath: string,
): Promise<void> {
  return invoke<void>('clear_dirty_buffer', { workspaceId, relativePath });
}

export async function getAppSettings(): Promise<AppSettings> {
  return invoke<AppSettings>('get_app_settings');
}

export async function updateAppSettings(settings: AppSettings): Promise<AppSettings> {
  return invoke<AppSettings>('update_app_settings', { settings });
}

export async function searchWorkspace(
  query: string,
  caseSensitive: boolean,
  maxResults = 150,
): Promise<SearchResponse> {
  return invoke<SearchResponse>('search_workspace', {
    query,
    caseSensitive,
    maxResults,
  });
}

export async function gitStatus(): Promise<GitStatusSummary> {
  return invoke<GitStatusSummary>('git_status');
}

export async function gitBranches(): Promise<GitBranchInfo[]> {
  return invoke<GitBranchInfo[]>('git_branches');
}

export async function gitFileDiff(relativePath: string, staged: boolean): Promise<GitFileDiff> {
  return invoke<GitFileDiff>('git_file_diff', { relativePath, staged });
}

export async function gitWorktrees(): Promise<GitWorktreeInfo[]> {
  return invoke<GitWorktreeInfo[]>('git_worktrees');
}

export async function gitWorktreeCreate(
  branchName: string,
  createBranch: boolean,
  baseRef?: string,
): Promise<GitWorktreeInfo> {
  return invoke<GitWorktreeInfo>('git_worktree_create', {
    branchName,
    createBranch,
    baseRef: baseRef?.trim() ? baseRef.trim() : null,
  });
}

export async function gitWorktreeRemove(worktreePath: string): Promise<void> {
  return invoke<void>('git_worktree_remove', { worktreePath });
}

export async function listServerProfiles(workspaceId?: string | null): Promise<ServerProfile[]> {
  return invoke<ServerProfile[]>('list_server_profiles', {
    workspaceId: workspaceId ?? null,
  });
}

export async function upsertServerProfile(input: ServerProfileInput): Promise<ServerProfile> {
  return invoke<ServerProfile>('upsert_server_profile', { input });
}

export async function deleteServerProfile(serverId: string): Promise<void> {
  return invoke<void>('delete_server_profile', { serverId });
}

export async function sshProbeHostKey(
  host: string,
  port: number,
): Promise<HostVerificationResult> {
  return invoke<HostVerificationResult>('ssh_probe_host_key', { host, port });
}

export async function sshTrustHostKey(
  host: string,
  port: number,
  observedEntryLine: string,
): Promise<HostVerificationResult> {
  return invoke<HostVerificationResult>('ssh_trust_host_key', {
    host,
    port,
    observedEntryLine,
  });
}

export async function sshForgetHostKey(host: string, port: number): Promise<void> {
  return invoke<void>('ssh_forget_host_key', { host, port });
}

export async function sshCollectMetrics(serverId: string): Promise<LinuxMetricsSnapshot> {
  return invoke<LinuxMetricsSnapshot>('ssh_collect_metrics', { serverId });
}

export async function sshGetHealthHistory(
  serverId: string,
  limit = 20,
): Promise<LinuxMetricsSnapshot[]> {
  return invoke<LinuxMetricsSnapshot[]>('ssh_get_health_history', { serverId, limit });
}

export async function sftpListDir(serverId: string, remotePath: string): Promise<SftpEntry[]> {
  return invoke<SftpEntry[]>('sftp_list_dir', { serverId, remotePath });
}

export async function sftpMkdir(serverId: string, remotePath: string): Promise<string> {
  return invoke<string>('sftp_mkdir', { serverId, remotePath });
}

export async function sftpRename(
  serverId: string,
  fromPath: string,
  toPath: string,
): Promise<string> {
  return invoke<string>('sftp_rename', { serverId, fromPath, toPath });
}

export async function sftpDownloadToWorkspace(
  serverId: string,
  remotePath: string,
  localRelativePath: string,
): Promise<SftpTransferResult> {
  return invoke<SftpTransferResult>('sftp_download_to_workspace', {
    serverId,
    remotePath,
    localRelativePath,
  });
}

export async function sftpUploadFromWorkspace(
  serverId: string,
  localRelativePath: string,
  remotePath: string,
  overwrite = false,
): Promise<SftpTransferResult> {
  return invoke<SftpTransferResult>('sftp_upload_from_workspace', {
    serverId,
    localRelativePath,
    remotePath,
    overwrite,
  });
}

/** Shell in `workdir` (an agent session's folder), or the workspace root when null. */
export async function ptySpawn(
  cols: number,
  rows: number,
  workdir: string | null = null,
): Promise<string> {
  return invoke<string>('pty_spawn', { cols, rows, workdir });
}

export async function ptySpawnSsh(
  serverId: string,
  cols: number,
  rows: number,
): Promise<string> {
  return invoke<string>('pty_spawn_ssh', { serverId, cols, rows });
}

export async function ptyWrite(sessionId: string, data: string): Promise<void> {
  return invoke<void>('pty_write', { sessionId, data });
}

export async function ptyResize(sessionId: string, cols: number, rows: number): Promise<void> {
  return invoke<void>('pty_resize', { sessionId, cols, rows });
}

export async function ptyInterrupt(sessionId: string): Promise<void> {
  return invoke<void>('pty_interrupt', { sessionId });
}

export async function ptyClose(sessionId: string): Promise<void> {
  return invoke<void>('pty_close', { sessionId });
}

export async function detectExternalEditors(): Promise<ExternalEditorInfo[]> {
  return invoke<ExternalEditorInfo[]>('detect_external_editors');
}

export async function openInExternalEditor(
  editorId: ExternalEditorId,
  relativePath?: string,
): Promise<void> {
  return invoke<void>('open_in_external_editor', {
    editorId,
    relativePath: relativePath ?? null,
  });
}

export async function githubAuthStatus(requestId?: string): Promise<GitHubAuthStatus> {
  return invoke<GitHubAuthStatus>('github_auth_status', {
    requestId: requestId ?? null,
  });
}

export async function githubDetectWorkspaceRepo(): Promise<GitHubRepoSlug | null> {
  return invoke<GitHubRepoSlug | null>('github_detect_workspace_repo');
}

export async function githubGetRepoBinding(): Promise<RepositoryBinding | null> {
  return invoke<RepositoryBinding | null>('github_get_repo_binding');
}

export async function githubSetRepoBinding(
  owner: string,
  repo: string,
  source: 'detected' | 'manual',
): Promise<RepositoryBinding> {
  return invoke<RepositoryBinding>('github_set_repo_binding', { owner, repo, source });
}

export async function githubClearRepoBinding(): Promise<void> {
  return invoke<void>('github_clear_repo_binding');
}

export async function githubGetRepo(
  slug: string,
  ifNoneMatch?: string | null,
  requestId?: string,
): Promise<GitHubApiResult<GitHubRepoSummary>> {
  return invoke<GitHubApiResult<GitHubRepoSummary>>('github_get_repo', {
    slug,
    ifNoneMatch: ifNoneMatch ?? null,
    requestId: requestId ?? null,
  });
}

export async function githubListPulls(
  slug: string,
  stateFilter: 'open' | 'closed' | 'all' = 'all',
  page = 1,
  perPage = 25,
  ifNoneMatch?: string | null,
  requestId?: string,
): Promise<GitHubApiResult<GitHubPullRequest[]>> {
  return invoke<GitHubApiResult<GitHubPullRequest[]>>('github_list_pulls', {
    slug,
    stateFilter,
    page,
    perPage,
    ifNoneMatch: ifNoneMatch ?? null,
    requestId: requestId ?? null,
  });
}

export async function githubListPullFiles(
  slug: string,
  number: number,
  requestId?: string,
): Promise<GitHubApiResult<GitHubPullFile[]>> {
  return invoke<GitHubApiResult<GitHubPullFile[]>>('github_list_pull_files', {
    slug,
    number,
    requestId: requestId ?? null,
  });
}

/** Opens an https://github.com/ page in the system browser (validated in Rust). */
export async function openGithubUrl(url: string): Promise<void> {
  return invoke<void>('open_github_url', { url });
}

/**
 * Opens an http(s) link in the system browser. The URL is normalised first
 * (IDN host → punycode, non-ASCII path → percent-encoded) and re-validated in
 * Rust. Returns false without calling Rust for anything that isn't http(s).
 */
export async function openExternalUrl(raw: string): Promise<boolean> {
  let href: string;
  try {
    const parsed = new URL(raw);
    if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false;
    href = parsed.href;
  } catch {
    return false;
  }
  await invoke<void>('open_external_url', { url: href });
  return true;
}

/** Checks out a pull request into a `nostd/pr-<n>` worktree. */
export async function gitWorktreeForPull(number: number): Promise<GitWorktreeInfo> {
  return invoke<GitWorktreeInfo>('git_worktree_for_pull', { number });
}

export async function githubListWorkflowRuns(
  slug: string,
  page = 1,
  perPage = 25,
  ifNoneMatch?: string | null,
  requestId?: string,
): Promise<GitHubApiResult<GitHubWorkflowRun[]>> {
  return invoke<GitHubApiResult<GitHubWorkflowRun[]>>('github_list_workflow_runs', {
    slug,
    page,
    perPage,
    ifNoneMatch: ifNoneMatch ?? null,
    requestId: requestId ?? null,
  });
}

export async function githubListRunJobs(
  slug: string,
  runId: number,
  ifNoneMatch?: string | null,
  requestId?: string,
): Promise<GitHubApiResult<GitHubWorkflowJob[]>> {
  return invoke<GitHubApiResult<GitHubWorkflowJob[]>>('github_list_run_jobs', {
    slug,
    runId,
    ifNoneMatch: ifNoneMatch ?? null,
    requestId: requestId ?? null,
  });
}

export async function githubGetJobLogs(
  slug: string,
  jobId: number,
  maxBytes?: number,
  requestId?: string,
): Promise<GitHubJobLogs> {
  return invoke<GitHubJobLogs>('github_get_job_logs', {
    slug,
    jobId,
    maxBytes: maxBytes ?? null,
    requestId: requestId ?? null,
  });
}

export async function githubCancelRequest(requestId: string): Promise<boolean> {
  return invoke<boolean>('github_cancel_request', { requestId });
}

export async function ptySpawnProvider(
  provider: AgentProviderId,
  cols: number,
  rows: number,
  profileId?: string | null,
  workdir: string | null = null,
): Promise<string> {
  return invoke<string>('pty_spawn_provider', {
    provider,
    profileId: profileId ?? null,
    cols,
    rows,
    workdir,
  });
}

export async function agentListProviders(): Promise<ProviderDescriptor[]> {
  return invoke<ProviderDescriptor[]>('agent_list_providers');
}

export async function agentGetProviderKeyStatus(): Promise<ProviderKeyStatus[]> {
  return invoke<ProviderKeyStatus[]>('agent_get_provider_key_status');
}

export async function agentSetProviderApiKey(
  provider: AgentProviderId,
  apiKey: string,
): Promise<ProviderKeyStatus> {
  return invoke<ProviderKeyStatus>('agent_set_provider_api_key', { provider, apiKey });
}

export async function agentDeleteProviderApiKey(
  provider: AgentProviderId,
): Promise<ProviderKeyStatus> {
  return invoke<ProviderKeyStatus>('agent_delete_provider_api_key', { provider });
}

export async function agentGetOllamaConfig(): Promise<OllamaConfigStatus> {
  return invoke<OllamaConfigStatus>('agent_get_ollama_config');
}

export async function agentSetOllamaEndpoint(endpoint: string): Promise<OllamaConfigStatus> {
  return invoke<OllamaConfigStatus>('agent_set_ollama_endpoint', { endpoint });
}

export async function agentListProfiles(
  provider: AgentProviderId,
): Promise<AgentAccountProfile[]> {
  return invoke<AgentAccountProfile[]>('agent_list_profiles', { provider });
}

export async function agentCreateProfile(
  provider: AgentProviderId,
  label: string,
): Promise<AgentAccountProfile> {
  return invoke<AgentAccountProfile>('agent_create_profile', { provider, label });
}

export async function agentDeleteProfile(
  provider: AgentProviderId,
  profileId: string,
): Promise<void> {
  return invoke<void>('agent_delete_profile', { provider, profileId });
}

export async function agentStartAcpSession(
  provider: AgentProviderId,
  profileId?: string | null,
  isolate = false,
  workdir: string | null = null,
  repoId: string | null = null,
): Promise<AgentSessionSummary> {
  return invoke<AgentSessionSummary>('agent_start_acp_session', {
    provider,
    profileId: profileId ?? null,
    isolate,
    workdir,
    repoId,
  });
}

export async function agentSessionEnvironment(sessionId: string): Promise<AgentSessionEnvironment> {
  return invoke<AgentSessionEnvironment>('agent_session_environment', { sessionId });
}

export async function agentSendPrompt(
  sessionId: string,
  prompt: string,
  model?: string | null,
  effort?: string | null,
  attachments: PromptAttachment[] = [],
): Promise<AgentPromptResult> {
  return invoke<AgentPromptResult>('agent_send_prompt', {
    sessionId,
    prompt,
    attachments,
    model: model ?? null,
    effort: effort ?? null,
  });
}

/** Stops the session's running prompt; the pending send resolves as cancelled. */
export async function agentCancelPrompt(sessionId: string): Promise<AgentSessionSummary> {
  return invoke<AgentSessionSummary>('agent_cancel_prompt', { sessionId });
}

export async function agentRespondPermission(
  sessionId: string,
  requestId: unknown,
  decision: PermissionDecision,
): Promise<void> {
  return invoke<void>('agent_respond_permission', { sessionId, requestId, decision });
}

export async function agentSetApprovalMode(
  sessionId: string,
  mode: import('./types').AgentApprovalMode,
): Promise<AgentSessionSummary> {
  return invoke<AgentSessionSummary>('agent_set_approval_mode', { sessionId, mode });
}

export async function agentGetSession(
  sessionId: string,
  sinceSequence?: number,
): Promise<AgentSessionDetail> {
  return invoke<AgentSessionDetail>(
    'agent_get_session',
    sinceSequence !== undefined ? { sessionId, sinceSequence } : { sessionId },
  );
}

export async function agentCloseSession(sessionId: string): Promise<void> {
  return invoke<void>('agent_close_session', { sessionId });
}

/** Moves an open Claude Code chat to another account profile (null = default). */
export async function agentContinueOnProfile(
  sessionId: string,
  fromProfileId: string | null,
  toProfileId: string | null,
): Promise<AgentSessionSummary> {
  return invoke<AgentSessionSummary>('agent_continue_on_profile', {
    sessionId,
    fromProfileId,
    toProfileId,
  });
}

/** Shows a live session's working folder in Finder / Explorer / the file manager. */
export async function agentRevealSessionFolder(sessionId: string): Promise<void> {
  return invoke<void>('agent_reveal_session_folder', { sessionId });
}

export async function agentSetModel(sessionId: string, modelId: string): Promise<void> {
  return invoke<void>('agent_set_model', { sessionId, modelId });
}

/** Saves a live session for resume after restart; false if nothing resumable yet. */
export async function agentSaveConversation(
  sessionId: string,
  profileId: string | null,
  title: string,
  prompts: unknown[],
): Promise<boolean> {
  return invoke<boolean>('agent_save_conversation', { sessionId, profileId, title, prompts });
}

export async function agentListConversations(): Promise<AgentConversationSummary[]> {
  return invoke<AgentConversationSummary[]>('agent_list_conversations');
}

export async function agentDeleteConversation(conversationId: string): Promise<void> {
  return invoke<void>('agent_delete_conversation', { conversationId });
}

export async function agentResumeConversation(conversationId: string): Promise<ResumedConversation> {
  return invoke<ResumedConversation>('agent_resume_conversation', { conversationId });
}

export async function onAgentPermissionRequest(
  handler: (payload: PendingPermissionItem) => void,
): Promise<UnlistenFn> {
  return listen<PendingPermissionItem>('agent:permission-request', (event) =>
    handler(event.payload),
  );
}

export async function onAgentStateChanged(
  handler: (payload: AgentSessionSummary) => void,
): Promise<UnlistenFn> {
  return listen<AgentSessionSummary>('agent:state-changed', (event) => handler(event.payload));
}

export async function githubListWorkflows(
  slug: string,
  requestId?: string,
): Promise<GitHubApiResult<GitHubWorkflowDef[]>> {
  return invoke<GitHubApiResult<GitHubWorkflowDef[]>>('github_list_workflows', {
    slug,
    requestId: requestId ?? null,
  });
}

export async function githubListEnvironments(
  slug: string,
  requestId?: string,
): Promise<GitHubApiResult<GitHubEnvironment[]>> {
  return invoke<GitHubApiResult<GitHubEnvironment[]>>('github_list_environments', {
    slug,
    requestId: requestId ?? null,
  });
}

export async function githubListDeployments(
  slug: string,
  environment?: string | null,
  page = 1,
  perPage = 25,
  requestId?: string,
): Promise<GitHubApiResult<GitHubDeployment[]>> {
  return invoke<GitHubApiResult<GitHubDeployment[]>>('github_list_deployments', {
    slug,
    environment: environment ?? null,
    page,
    perPage,
    requestId: requestId ?? null,
  });
}

export async function githubDispatchWorkflow(params: {
  slug: string;
  workflowId: string;
  gitRef: string;
  environment: string;
  approvedProduction: boolean;
  serverId?: string | null;
  notes?: string | null;
  inputs?: Record<string, unknown> | null;
  requestId?: string;
}): Promise<DeploymentRecord> {
  return invoke<DeploymentRecord>('github_dispatch_workflow', {
    slug: params.slug,
    workflowId: params.workflowId,
    gitRef: params.gitRef,
    environment: params.environment,
    approvedProduction: params.approvedProduction,
    serverId: params.serverId ?? null,
    notes: params.notes ?? null,
    inputs: params.inputs ?? null,
    requestId: params.requestId ?? null,
  });
}

export async function githubRerunWorkflow(
  slug: string,
  runId: number,
  failedOnly: boolean,
  requestId?: string,
): Promise<void> {
  return invoke<void>('github_rerun_workflow', {
    slug,
    runId,
    failedOnly,
    requestId: requestId ?? null,
  });
}

export async function githubCancelWorkflowRun(
  slug: string,
  runId: number,
  requestId?: string,
): Promise<void> {
  return invoke<void>('github_cancel_workflow_run', {
    slug,
    runId,
    requestId: requestId ?? null,
  });
}

export async function githubAnalyzeWorkflows(): Promise<import('./types').WorkflowAnalysis[]> {
  return invoke<import('./types').WorkflowAnalysis[]>('github_analyze_workflows');
}

export async function projectConfigLoad(): Promise<ProjectConfigSummary | null> {
  return invoke<ProjectConfigSummary | null>('project_config_load');
}

export async function projectConfigExport(repository?: string | null): Promise<string> {
  return invoke<string>('project_config_export', { repository: repository ?? null });
}

export async function cicdListDeploymentHistory(limit = 50): Promise<DeploymentRecord[]> {
  return invoke<DeploymentRecord[]>('cicd_list_deployment_history', { limit });
}

export async function cicdRecordRollback(params: {
  repoSlug: string;
  environment: string;
  targetRef: string;
  approvedProduction: boolean;
  serverId?: string | null;
  notes?: string | null;
}): Promise<DeploymentRecord> {
  return invoke<DeploymentRecord>('cicd_record_rollback', {
    repoSlug: params.repoSlug,
    environment: params.environment,
    targetRef: params.targetRef,
    approvedProduction: params.approvedProduction,
    serverId: params.serverId ?? null,
    notes: params.notes ?? null,
  });
}

export async function infraGetSnapshot(serverId: string): Promise<InfraSnapshot> {
  return invoke<InfraSnapshot>('infra_get_snapshot', { serverId });
}

export async function infraGetLogs(
  serverId: string,
  kind: 'systemd' | 'docker',
  targetName: string,
  lines = 100,
): Promise<string> {
  return invoke<string>('infra_get_logs', { serverId, kind, targetName, lines });
}

export async function infraExecuteAction(
  request: InfraActionRequest,
): Promise<InfraActionOutcome> {
  return invoke<InfraActionOutcome>('infra_execute_action', { request });
}

export async function infraListAuditLogs(
  serverId: string,
  limit = 40,
): Promise<InfraAuditRecord[]> {
  return invoke<InfraAuditRecord[]>('infra_list_audit_logs', { serverId, limit });
}

export async function agentSanitizeAttachment(
  label: string,
  sourceKind: DiagnosticSourceKind,
  rawContent: string,
  maxBytes?: number,
): Promise<DiagnosticAttachment> {
  return invoke<DiagnosticAttachment>('agent_sanitize_attachment', {
    label,
    sourceKind,
    rawContent,
    maxBytes: maxBytes ?? null,
  });
}

export async function agentBuildDiagnosticPrompt(
  userQuestion: string,
  attachments: DiagnosticAttachment[],
): Promise<string> {
  return invoke<string>('agent_build_diagnostic_prompt', { userQuestion, attachments });
}

export async function agentBuildReview(
  sourceSessionId: string | null,
  input: ReviewRequestInput,
  workdir: string | null = null,
): Promise<ReviewRequest> {
  return invoke<ReviewRequest>('agent_build_review', { sourceSessionId, workdir, input });
}

/** Per-file +/- counts of a session's uncommitted changes (read-only). */
export async function agentReviewDiffstat(
  sourceSessionId: string,
): Promise<import('./types').ReviewDiffStat> {
  return invoke('agent_review_diffstat', { sourceSessionId });
}

/** Current change-set fingerprint of a session's directory (compare with a review's treeId). */
export async function agentReviewTreeId(
  sourceSessionId: string,
  scope: import('./types').ReviewDiffScope,
): Promise<string> {
  return invoke('agent_review_tree_id', { sourceSessionId, scope });
}

/** Commits reviewed changes; only ever called from the user's "Approve & commit" click. */
export async function agentReviewCommit(params: {
  sourceSessionId: string | null;
  scope: import('./types').ReviewDiffScope;
  approvedTree: string;
  message: string;
  /** The stored review whose recorded approval this commit consumes. */
  reviewRunId: string;
}): Promise<import('./types').ReviewCommitResult> {
  return invoke('agent_review_commit', params);
}

/** Pushes an approved commit and opens a PR; only from the user's click. */
export async function agentReviewPublish(params: {
  sourceSessionId: string | null;
  approvedSha: string;
  base: string;
  title: string;
  body: string;
  draft: boolean;
  /** SC-16: the review whose task (if any) the opened PR is linked to. */
  reviewRunId?: string | null;
}): Promise<import('./types').ReviewPublishResult> {
  return invoke('agent_review_publish', params);
}

/** SC-16: task links of the given pull request URLs in a workspace. */
export async function taskLinksForPulls(
  workspaceId: string,
  urls: string[],
): Promise<import('./types').TaskLink[]> {
  return invoke('task_links_for_pulls', { workspaceId, urls });
}

/** SC-16: every link of one task. */
export async function taskLinksList(
  workspaceId: string,
  taskId: string,
): Promise<import('./types').TaskLink[]> {
  return invoke('task_links_list', { workspaceId, taskId });
}

/** SC-16: records the CI result of a linked PR as `ci` evidence; user click only. */
export async function taskLinkRecordCi(
  workspaceId: string,
  taskId: string,
  pullUrl: string,
): Promise<import('./types').CiRecordResult> {
  return invoke('task_link_record_ci', { workspaceId, taskId, pullUrl });
}

/**
 * Parses a reviewer's reply. `requirementIds`: the ids a task-linked
 * reviewer was given (SC-11); unknown ids are dropped in Rust.
 */
export async function agentParseReview(
  agentOutput: string,
  requirementIds: string[] | null = null,
): Promise<ReviewReport> {
  return invoke<ReviewReport>('agent_parse_review', { agentOutput, requirementIds });
}

export async function agentExtractProposedFixes(
  agentOutput: string,
): Promise<ProposedFixPlan> {
  return invoke<ProposedFixPlan>('agent_extract_proposed_fixes', { agentOutput });
}

export async function runtimeGetBudgetSnapshot(): Promise<RuntimeBudgetSnapshot> {
  return invoke<RuntimeBudgetSnapshot>('runtime_get_budget_snapshot');
}

export async function runtimeListLspServers(): Promise<LspServerStatus[]> {
  return invoke<LspServerStatus[]>('runtime_list_lsp_servers');
}

export async function runtimeValidatePreviewUrl(url: string): Promise<string> {
  return invoke<string>('runtime_validate_preview_url', { url });
}

export async function remoteCheckReconnectConflict(params: {
  serverId: string;
  remotePath: string;
  baseHash: string;
  latestRemoteContent: string;
  localDraftDirty: boolean;
}): Promise<RemoteReconnectCheck> {
  return invoke<RemoteReconnectCheck>('remote_check_reconnect_conflict', params);
}

export async function lspStartServer(serverId: string): Promise<LspSessionInfo> {
  return invoke<LspSessionInfo>('lsp_start_server', { serverId });
}

export async function lspStopServer(serverId: string): Promise<void> {
  return invoke<void>('lsp_stop_server', { serverId });
}

export async function lspNotifyDocument(params: {
  serverId: string;
  relativePath: string;
  languageId: string;
  version: number;
  text: string;
  isOpen: boolean;
}): Promise<void> {
  return invoke<void>('lsp_notify_document', params);
}

export async function lspGetDiagnostics(
  serverId: string,
  relativePath: string,
): Promise<LspDiagnostic[]> {
  return invoke<LspDiagnostic[]>('lsp_get_diagnostics', { serverId, relativePath });
}

export async function lspRequestCompletions(
  serverId: string,
  relativePath: string,
  line: number,
  character: number,
): Promise<import('./types').LspCompletionItem[]> {
  return invoke<import('./types').LspCompletionItem[]>('lsp_request_completions', {
    serverId,
    relativePath,
    line,
    character,
  });
}

export async function lspRequestHover(
  serverId: string,
  relativePath: string,
  line: number,
  character: number,
): Promise<import('./types').LspHoverResult | null> {
  return invoke<import('./types').LspHoverResult | null>('lsp_request_hover', {
    serverId,
    relativePath,
    line,
    character,
  });
}

export async function lspListActive(): Promise<LspSessionInfo[]> {
  return invoke<LspSessionInfo[]>('lsp_list_active');
}

export async function extensionsList(): Promise<ExtensionRecord[]> {
  return invoke<ExtensionRecord[]>('extensions_list');
}

export async function extensionsSetEnabled(
  extensionId: string,
  enabled: boolean,
): Promise<ExtensionRecord[]> {
  return invoke<ExtensionRecord[]>('extensions_set_enabled', { extensionId, enabled });
}

export async function onPtyData(
  handler: (payload: PtyDataPayload) => void,
): Promise<UnlistenFn> {
  return listen<PtyDataPayload>('pty:data', (event) => handler(event.payload));
}

export async function onPtyExit(
  handler: (payload: PtyExitPayload) => void,
): Promise<UnlistenFn> {
  return listen<PtyExitPayload>('pty:exit', (event) => handler(event.payload));
}

export async function onWorkspaceFsChanged(
  handler: (payload: WorkspaceFsEventPayload) => void,
): Promise<UnlistenFn> {
  return listen<WorkspaceFsEventPayload>('workspace:fs-changed', (event) =>
    handler(event.payload),
  );
}

export function formatIpcError(err: unknown): string {
  if (typeof err === 'object' && err !== null && 'message' in err) {
    const payload = err as Partial<AppErrorPayload>;
    if (typeof payload.code === 'string' && typeof payload.message === 'string') {
      return `[${payload.code}] ${payload.message}`;
    }
    if (typeof payload.message === 'string') {
      return payload.message;
    }
  }
  if (err instanceof Error) {
    return err.message;
  }
  return String(err);
}

// SC-07: opt-in context index. Ids only; the backend resolves the scope.
import type {
  ContextIndexProgress,
  ContextIndexStatus,
  ContextSearchHit,
} from './types';

export async function contextIndexStatus(workspaceId: string): Promise<ContextIndexStatus> {
  return invoke<ContextIndexStatus>('context_index_status', { workspaceId });
}

export async function contextIndexEnable(
  workspaceId: string,
  repoId: string,
  enabled: boolean,
): Promise<void> {
  return invoke<void>('context_index_enable', { workspaceId, repoId, enabled });
}

/** Queues a reconcile scan (`rebuild` re-reads every file). Returns the operation id. */
export async function contextIndexStart(
  workspaceId: string,
  repoIds: string[],
  rebuild = false,
): Promise<string> {
  return invoke<string>('context_index_start', { workspaceId, repoIds, rebuild });
}

export async function contextIndexCancel(opId: string): Promise<boolean> {
  return invoke<boolean>('context_index_cancel', { opId });
}

export async function contextIndexClear(workspaceId: string, repoId: string): Promise<void> {
  return invoke<void>('context_index_clear', { workspaceId, repoId });
}

export async function contextSearch(
  workspaceId: string,
  repoIds: string[],
  query: string,
  limit?: number,
): Promise<ContextSearchHit[]> {
  return invoke<ContextSearchHit[]>('context_search', {
    workspaceId,
    repoIds,
    query,
    limit: limit ?? null,
  });
}

export async function onContextIndexProgress(
  handler: (payload: ContextIndexProgress) => void,
): Promise<UnlistenFn> {
  return listen<ContextIndexProgress>('context:index-progress', (event) =>
    handler(event.payload),
  );
}

// SC-03: review evidence persisted in SQLite.
export async function reviewRunSave<Run>(
  run: Run,
  taskRunId: string | null = null,
): Promise<import('./types').ReviewRunRecord<Run>> {
  return invoke('review_run_save', { run, taskRunId });
}

export async function reviewRunList<Run>(
  filter: { sourceSessionId?: string | null; workdir?: string | null; limit?: number } = {},
): Promise<import('./types').ReviewRunRecord<Run>[]> {
  return invoke('review_run_list', {
    sourceSessionId: filter.sourceSessionId ?? null,
    workdir: filter.workdir ?? null,
    limit: filter.limit ?? null,
  });
}

export async function reviewRunDelete(runId: string): Promise<void> {
  return invoke('review_run_delete', { runId });
}

export async function reviewFindingSetStatus(
  runId: string,
  findingId: string,
  status: import('./types').ReviewFindingStatus,
  reason: string | null = null,
): Promise<import('./types').ReviewFindingRow> {
  return invoke('review_finding_set_status', { runId, findingId, status, reason });
}

export async function reviewApprovalRecord(
  runId: string,
  treeId: string,
  decision: import('./types').ReviewApprovalDecision,
): Promise<import('./types').ReviewApprovalRow> {
  return invoke('review_approval_record', { runId, treeId, decision });
}

/** One-time import of the legacy localStorage review runs (idempotent by run id). */
export async function reviewImportLegacy(
  runs: unknown[],
): Promise<import('./types').ReviewLegacyImportCounts> {
  return invoke('review_import_legacy', { runs });
}

// SC-08: retrieval and context packages. Ids only; scope resolved in Rust.
import type {
  SpeckitAction,
  SpeckitActionPreview,
  SpeckitActionResult,
  SpeckitDiscovery,
  SpeckitIdPattern,
  SpeckitImportPreview,
  SpeckitImported,
  ContextManifest,
  ContextPackagePreview,
  ContextPackageSummary,
  ContextRequest,
  ContextStrategy,
  TaskContextStage,
} from './types';

/** Builds a package off the UI thread; returns the manifest (no bodies). */
export async function contextRetrieve(request: ContextRequest): Promise<ContextManifest> {
  return invoke<ContextManifest>('context_retrieve', { request });
}

/** Bodies re-validated against disk (stale or changed items have none). */
export async function contextPackagePreview(
  workspaceId: string,
  packageId: string,
): Promise<ContextPackagePreview> {
  return invoke<ContextPackagePreview>('context_package_preview', { workspaceId, packageId });
}

/** One Markdown block (untrusted-data header, provenance) for an attachment. */
export async function contextPackageRender(workspaceId: string, packageId: string): Promise<string> {
  return invoke<string>('context_package_render', { workspaceId, packageId });
}

export async function contextPackageList(workspaceId: string): Promise<ContextPackageSummary[]> {
  return invoke<ContextPackageSummary[]>('context_package_list', { workspaceId });
}

// Native specifications (SC-04).
export async function listSpecs(
  workspaceId: string,
  filter: SpecListFilter | null = null,
  limit: number | null = null,
  offset: number | null = null,
): Promise<SpecPage> {
  return invoke<SpecPage>('spec_list', { workspaceId, filter, limit, offset });
}

export async function createSpec(workspaceId: string, homeRepoId: string, title: string): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_create', { workspaceId, homeRepoId, title });
}

export async function getSpec(workspaceId: string, specId: string): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_get', { workspaceId, specId });
}

export async function saveSpecFile(
  workspaceId: string,
  specId: string,
  file: SpecFileKind,
  content: string,
  expectedHash: string | null,
  lineEnding: 'lf' | 'crlf' | null = null,
): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_save_file', { workspaceId, specId, file, content, expectedHash, lineEnding });
}

export async function transitionSpec(
  workspaceId: string,
  specId: string,
  to: SpecState,
  expectedRevision: number,
): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_transition', { workspaceId, specId, to, expectedRevision });
}

export async function archiveSpec(workspaceId: string, specId: string, expectedRevision: number): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_archive', { workspaceId, specId, expectedRevision });
}

export async function restoreSpec(workspaceId: string, specId: string, expectedRevision: number): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_restore', { workspaceId, specId, expectedRevision });
}

export async function setSpecClarification(
  workspaceId: string,
  specId: string,
  key: string,
  answer: string | null,
  status: ClarificationStatus,
): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_set_clarification', { workspaceId, specId, key, answer, status });
}

export async function speckitDiscover(workspaceId: string, repoId: string): Promise<SpeckitDiscovery> {
  return invoke<SpeckitDiscovery>('speckit_discover', { workspaceId, repoId });
}

export async function speckitImportPreview(
  workspaceId: string,
  repoId: string,
  featureDirs: string[],
  patterns: SpeckitIdPattern[] | null = null,
): Promise<SpeckitImportPreview> {
  return invoke<SpeckitImportPreview>('speckit_import_preview', { workspaceId, repoId, featureDirs, patterns });
}

export async function speckitImport(
  workspaceId: string,
  repoId: string,
  featureDirs: string[],
  expectedHashes: Record<string, string>,
  patterns: SpeckitIdPattern[],
  patternsDigest: string,
): Promise<SpeckitImported[]> {
  return invoke<SpeckitImported[]>('speckit_import', {
    workspaceId,
    repoId,
    featureDirs,
    expectedHashes,
    patterns,
    patternsDigest,
  });
}

export async function speckitActionPreview(
  workspaceId: string,
  repoId: string,
  action: SpeckitAction,
): Promise<SpeckitActionPreview> {
  return invoke<SpeckitActionPreview>('speckit_action_preview', { workspaceId, repoId, action });
}

export async function speckitActionRun(
  workspaceId: string,
  previewId: string,
  acknowledgeIgnored = false,
): Promise<SpeckitActionResult> {
  return invoke<SpeckitActionResult>('speckit_action_run', { workspaceId, previewId, acknowledgeIgnored });
}

export async function speckitActionCancel(previewId: string): Promise<boolean> {
  return invoke<boolean>('speckit_action_cancel', { previewId });
}

export async function exportSpec(workspaceId: string, specId: string): Promise<SpecExport> {
  return invoke<SpecExport>('spec_export', { workspaceId, specId });
}

/** SC-09: REQ keys of the linked spec (validated against spec.md in Rust). */
export async function setTaskRequirements(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  requirementKeys: string[],
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_set_requirements', {
    workspaceId,
    taskId,
    expectedRevision,
    requirementKeys,
  });
}

/** SC-09: a stage context package for a task (manifest only; nothing is sent). */
export async function taskContextBuild(
  workspaceId: string,
  taskId: string,
  stage: TaskContextStage,
  budgetTokens: number | null,
  strategy: ContextStrategy | null,
  opId: string | null,
): Promise<ContextManifest> {
  return invoke<ContextManifest>('task_context_build', {
    workspaceId,
    taskId,
    stage,
    budgetTokens,
    strategy,
    opId,
  });
}

export async function setTaskSpec(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  specId: string | null,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_set_spec', { workspaceId, taskId, expectedRevision, specId });
}

// Plans, approvals, workflow modes, gates and stages (SC-06).

/** Approves a spec bound to the spec.md hash the UI loaded (Conflict if it changed). */
export async function approveSpec(
  workspaceId: string,
  specId: string,
  expectedHash: string,
  note: string | null = null,
): Promise<SpecDetail> {
  return invoke<SpecDetail>('spec_approve', { workspaceId, specId, expectedHash, note });
}

export async function approvePlan(
  workspaceId: string,
  specId: string,
  expectedHash: string,
  note: string | null = null,
): Promise<SpecDetail> {
  return invoke<SpecDetail>('plan_approve', { workspaceId, specId, expectedHash, note });
}

export async function getPlan(workspaceId: string, specId: string): Promise<PlanView> {
  return invoke<PlanView>('plan_get', { workspaceId, specId });
}

export async function listApprovals(
  workspaceId: string,
  targetKind: 'spec' | 'plan',
  targetId: string,
): Promise<ApprovalRecord[]> {
  return invoke<ApprovalRecord[]>('approval_list', { workspaceId, targetKind, targetId });
}

export async function setTaskWorkflowMode(
  workspaceId: string,
  taskId: string,
  mode: WorkflowMode,
  expectedRevision: number,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_set_workflow_mode', { workspaceId, taskId, mode, expectedRevision });
}

export async function linkTaskPlan(
  workspaceId: string,
  taskId: string,
  expectedRevision: number,
  planId: string | null,
): Promise<TaskDetail> {
  return invoke<TaskDetail>('task_link_plan', { workspaceId, taskId, expectedRevision, planId });
}

export async function getTaskGates(workspaceId: string, taskId: string): Promise<TaskGates> {
  return invoke<TaskGates>('task_gates', { workspaceId, taskId });
}

export async function getTaskStages(workspaceId: string, taskId: string): Promise<StageRun[]> {
  return invoke<StageRun[]>('task_stages', { workspaceId, taskId });
}

/** The task most recently run with this agent session, or null. */
export async function taskForSession(sessionId: string): Promise<TaskDetail | null> {
  return invoke<TaskDetail | null>('task_for_session', { sessionId });
}

// SC-10: validation commands (explicit user runs only), evidence, coverage.
import type {
  EvidenceResult,
  EvidenceRow,
  RepoValidation,
  TraceabilityView,
  ValidationRunResult,
  WaiverKind,
  WaiverRow,
} from './types';

export async function validationCommands(workspaceId: string, repoId: string): Promise<RepoValidation> {
  return invoke<RepoValidation>('validation_commands', { workspaceId, repoId });
}

/** Runs one declared command; `expectedArgv` is what the user saw. */
export async function validationRun(args: {
  workspaceId: string;
  specId: string;
  repoId: string;
  commandId: string;
  expectedArgv: string[];
  criterionKeys: string[];
  taskId?: string | null;
  runId?: string | null;
  opId: string;
}): Promise<ValidationRunResult> {
  return invoke<ValidationRunResult>('validation_run', {
    taskId: null,
    runId: null,
    ...args,
  });
}

export async function validationCancel(opId: string): Promise<boolean> {
  return invoke<boolean>('validation_cancel', { opId });
}

export async function traceabilityGet(workspaceId: string, specId: string): Promise<TraceabilityView> {
  return invoke<TraceabilityView>('traceability_get', { workspaceId, specId });
}

export async function evidenceAddManual(
  workspaceId: string,
  specId: string,
  repoId: string,
  criterionKeys: string[],
  result: EvidenceResult,
  note: string,
): Promise<EvidenceRow[]> {
  return invoke<EvidenceRow[]>('evidence_add_manual', {
    workspaceId,
    specId,
    repoId,
    criterionKeys,
    result,
    note,
  });
}

export async function evidenceLink(
  workspaceId: string,
  specId: string,
  evidenceId: string,
  criterionKeys: string[],
): Promise<EvidenceRow[]> {
  return invoke<EvidenceRow[]>('evidence_link', { workspaceId, specId, evidenceId, criterionKeys });
}

export async function evidenceWaive(
  workspaceId: string,
  specId: string,
  target: { requirementKey?: string | null; criterionKey?: string | null },
  kind: WaiverKind,
  reason: string,
): Promise<WaiverRow> {
  return invoke<WaiverRow>('evidence_waive', {
    workspaceId,
    specId,
    requirementKey: target.requirementKey ?? null,
    criterionKey: target.criterionKey ?? null,
    kind,
    reason,
  });
}

/** Stale dependencies of one spec or one task (SC-11), from hashes now. */
export async function driftGet(
  workspaceId: string,
  target: { specId: string } | { taskId: string },
): Promise<import('./types').DriftItem[]> {
  return invoke('drift_get', {
    workspaceId,
    specId: 'specId' in target ? target.specId : null,
    taskId: 'taskId' in target ? target.taskId : null,
  });
}

// SC-14: approved engineering memory and checkpoints.
import type { MemoryInput, MemoryKind, MemoryRecord, MemoryWithConflicts, SnapshotRestore } from './types';

export async function memoryList(workspaceId: string): Promise<MemoryRecord[]> {
  return invoke<MemoryRecord[]>('context_memory_list', { workspaceId });
}

export async function memoryCreate(workspaceId: string, input: MemoryInput): Promise<MemoryWithConflicts> {
  return invoke<MemoryWithConflicts>('context_memory_create', { workspaceId, input });
}

export async function memoryApprove(workspaceId: string, memoryId: string): Promise<MemoryWithConflicts> {
  return invoke<MemoryWithConflicts>('context_memory_approve', { workspaceId, memoryId });
}

export async function memoryReject(workspaceId: string, memoryId: string): Promise<MemoryRecord> {
  return invoke<MemoryRecord>('context_memory_reject', { workspaceId, memoryId });
}

export async function memoryEdit(
  workspaceId: string,
  memoryId: string,
  body: string,
  kind: MemoryKind | null = null,
): Promise<MemoryWithConflicts> {
  return invoke<MemoryWithConflicts>('context_memory_edit', { workspaceId, memoryId, body, kind });
}

export async function memorySupersede(workspaceId: string, memoryId: string, supersedesId: string): Promise<MemoryRecord> {
  return invoke<MemoryRecord>('context_memory_supersede', { workspaceId, memoryId, supersedesId });
}

export async function memoryDelete(workspaceId: string, memoryId: string): Promise<void> {
  return invoke<void>('context_memory_delete', { workspaceId, memoryId });
}

export async function memoryDeleteAll(workspaceId: string): Promise<number> {
  return invoke<number>('context_memory_delete_all', { workspaceId });
}

export async function memoryExport(workspaceId: string): Promise<string> {
  return invoke<string>('context_memory_export', { workspaceId });
}

export async function snapshotCreate(workspaceId: string, taskId: string, nextSteps: string): Promise<MemoryRecord> {
  return invoke<MemoryRecord>('context_snapshot_create', { workspaceId, taskId, nextSteps });
}

export async function snapshotRestore(workspaceId: string, taskId: string): Promise<SnapshotRestore> {
  return invoke<SnapshotRestore>('context_snapshot_restore', { workspaceId, taskId });
}

// Remote session control (ADR 0004)
export async function remoteGetStatus(): Promise<RemoteStatus> {
  return invoke<RemoteStatus>('remote_get_status');
}

export async function remoteSetEnabled(enabled: boolean): Promise<RemoteStatus> {
  return invoke<RemoteStatus>('remote_set_enabled', { enabled });
}

export async function remoteUpdateSettings(port: number, publicUrl: string | null): Promise<RemoteStatus> {
  return invoke<RemoteStatus>('remote_update_settings', { input: { port, publicUrl } });
}

export async function remoteStartPairing(): Promise<RemotePairingTicket> {
  return invoke<RemotePairingTicket>('remote_start_pairing');
}

export async function remoteCancelPairing(): Promise<void> {
  return invoke<void>('remote_cancel_pairing');
}

export async function remoteRevokeDevice(deviceId: string): Promise<RemoteStatus> {
  return invoke<RemoteStatus>('remote_revoke_device', { deviceId });
}

export async function remoteSetDeviceScope(deviceId: string, scope: RemoteScope): Promise<RemoteStatus> {
  return invoke<RemoteStatus>('remote_set_device_scope', { deviceId, scope });
}

export async function onRemotePrompt(handler: (ev: RemotePromptEvent) => void): Promise<UnlistenFn> {
  return listen<RemotePromptEvent>('remote:prompt', (event) => handler(event.payload));
}

export async function onRemotePermissionAnswered(
  handler: (ev: RemotePermissionAnsweredEvent) => void,
): Promise<UnlistenFn> {
  return listen<RemotePermissionAnsweredEvent>('remote:permission-answered', (event) => handler(event.payload));
}

export async function onRemoteAudit(handler: () => void): Promise<UnlistenFn> {
  return listen('remote:audit', () => handler());
}

export async function remoteDetectTailscale(): Promise<string | null> {
  return invoke<string | null>('remote_detect_tailscale');
}

export async function onRemotePaired(handler: (device: RemoteDevice) => void): Promise<UnlistenFn> {
  return listen<RemoteDevice>('remote:paired', (event) => handler(event.payload));
}

/** Shares one chat with paired phones, or stops sharing it (ADR 0004). */
export async function agentSetRemoteShared(sessionId: string, shared: boolean): Promise<AgentSessionSummary> {
  return invoke<AgentSessionSummary>('agent_set_remote_shared', { sessionId, shared });
}
