export interface WorkspaceInfo {
  canonicalPath: string;
  name: string;
}

export interface WorkspaceRecord {
  id: string;
  canonicalPath: string;
  name: string;
  pinned: boolean;
  lastOpenedMs: number;
}

export interface WorkspaceGroupRepo {
  workspaceId: string;
  name: string;
  canonicalPath: string;
  role: string | null;
  defaultBranch: string | null;
  /** Ids of repositories of the same workspace this one depends on. */
  dependsOn: string[];
}

export interface WorkspaceGroupRepoUpdate {
  role: string | null;
  defaultBranch: string | null;
  dependsOn: string[];
}

/** Dependencies-first repository order; `layers[n]` only depends on earlier layers. */
export interface DependencyOrder {
  order: string[];
  layers: string[][];
}

/**
 * Repositories of one workspace an operation may touch (SC-01). Ids only;
 * resolved and validated in Rust (membership of *this* workspace, registered
 * location, base ref syntax).
 */
export interface RepoScope {
  /** Workspace (group) id. */
  workspaceId: string;
  repoIds: string[];
  primaryRepoId?: string | null;
  /** Optional base ref per repository id. */
  baseRefs?: Record<string, string>;
}

export interface ResolvedScopeRepo {
  id: string;
  name: string;
  canonicalPath: string;
}

export interface ResolvedScope {
  workspaceId: string;
  /** In request order, duplicates removed. */
  repos: ResolvedScopeRepo[];
  primaryRepoId: string | null;
  baseRefs: Record<string, string>;
}

/** Persistent task lifecycle (SC-02); transitions are enforced in Rust. */
export type TaskState =
  | 'backlog'
  | 'ready'
  | 'running'
  | 'awaiting_input'
  | 'awaiting_approval'
  | 'blocked'
  | 'validating'
  | 'reviewing'
  | 'completed'
  | 'failed'
  | 'canceled'
  | 'stale';

export type TaskRunState =
  | 'queued'
  | 'running'
  | 'paused'
  | 'awaiting_input'
  | 'awaiting_approval'
  | 'failed'
  | 'canceled'
  | 'completed'
  | 'interrupted';

/** List row: no description, runs or dependencies (load the detail on demand). */
export interface TaskSummary {
  id: string;
  workspaceId: string;
  /** Per-workspace key, e.g. `TASK-0001`. */
  stableKey: string;
  title: string;
  state: TaskState;
  /** Why the task is in this state (e.g. interrupted by a restart). */
  stateReason: string | null;
  workflowMode: string;
  primaryRepoId: string | null;
  repoIds: string[];
  /** Optimistic concurrency token; pass it back as `expectedRevision`. */
  revision: number;
  updatedMs: number;
}

export interface TaskRef {
  id: string;
  stableKey: string;
  title: string;
  state: TaskState;
}

export interface TaskRun {
  id: string;
  taskId: string;
  sessionId: string | null;
  provider: string | null;
  profileId: string | null;
  repoId: string;
  state: TaskRunState;
  checkpointBase: string | null;
  checkpointHead: string | null;
  startedMs: number;
  endedMs: number | null;
  error: string | null;
}

export interface TaskDetail extends TaskSummary {
  /** Redacted. */
  description: string;
  specId: string | null;
  planId: string | null;
  createdMs: number;
  /** `outOfScopeReason`: taken out of scope after a partial failure (SC-12). */
  repos: { repoId: string; baseRef: string | null; outOfScopeReason?: string | null }[];
  dependencies: TaskRef[];
  dependents: TaskRef[];
  /** Stable keys of prerequisites that are not completed. */
  blockedBy: string[];
  /** Legal next states (from the Rust transition table). */
  allowedTransitions: TaskState[];
  /** Newest first. */
  runs: TaskRun[];
  /** REQ keys of the linked spec this task addresses (SC-09). */
  requirementKeys: string[];
}

export interface TaskPage {
  tasks: TaskSummary[];
  total: number;
  nextOffset: number | null;
}

export interface TaskRunStartInput {
  workspaceId: string;
  taskId: string;
  expectedRevision: number;
  repoId: string;
  sessionId?: string | null;
  provider?: AgentProviderId | null;
  profileId?: string | null;
}

export interface TaskRunFinishInput {
  workspaceId: string;
  taskId: string;
  runId: string;
  expectedRevision: number;
  state: 'completed' | 'failed' | 'canceled';
  checkpointHead?: string | null;
  error?: string | null;
}

/** Coordinated release step (W11): dispatch an existing workflow, or a manual checklist item. */
export type ReleaseStepKind = 'dispatch-workflow' | 'manual';
export type ReleaseStepStatus = 'pending' | 'running' | 'succeeded' | 'failed' | 'skipped';

export interface ReleaseStepInput {
  repoId: string;
  kind: ReleaseStepKind;
  workflowId?: string | null;
  workflowName?: string | null;
  gitRef?: string | null;
  environment?: string | null;
  label?: string | null;
}

export interface ReleaseStep {
  repoId: string;
  /** Dependency layer; locked until every earlier step succeeded or was skipped. */
  layer: number;
  kind: ReleaseStepKind;
  workflowId: string | null;
  workflowName: string | null;
  gitRef: string | null;
  environment: string | null;
  /** Redacted checklist text (manual steps). */
  label: string | null;
  status: ReleaseStepStatus;
  runId: number | null;
  runUrl: string | null;
  note: string | null;
  startedMs: number | null;
  updatedMs: number;
}

export interface ReleasePlan {
  id: string;
  groupId: string;
  name: string;
  steps: ReleaseStep[];
  createdMs: number;
  updatedMs: number;
}

/** Persisted per-repository progress of a workspace task (W8). */
export type OrchestrationRepoStatus = 'pending' | 'running' | 'done' | 'failed';

export interface OrchestrationRepo {
  repoId: string;
  /** Dependency layer; layer n starts after layers < n are done. */
  layer: number;
  status: OrchestrationRepoStatus;
  sessionId: string | null;
  /** The task run this repository's session records (task-linked only, SC-12). */
  taskRunId?: string | null;
}

/** A cross-repository task: one isolated agent session per repository. */
export interface Orchestration {
  id: string;
  groupId: string;
  /** Redacted task text. */
  task: string;
  provider: AgentProviderId;
  profileId: string | null;
  /** Layers up to this one were released with "continue anyway" (-1 = none). */
  releasedLayer: number;
  /** The SC-02 task this orchestration runs (SC-12); null for a plain workspace task. */
  taskId?: string | null;
  /** The W8 status was recorded but the task-run sync failed (SC-12). */
  syncError?: string | null;
  repos: OrchestrationRepo[];
  createdMs: number;
  updatedMs: number;
}

/** A named workspace: an ordered group of repositories, one of them active. */
export interface WorkspaceGroup {
  id: string;
  name: string;
  activeRepoId: string | null;
  lastOpenedMs: number;
  repos: WorkspaceGroupRepo[];
}

/** Result of writing `.nostd/workspace.json` (W12). */
export interface WorkspaceExportResult {
  path: string;
  repositories: number;
}

export type ResolvedRepoStatus = 'found' | 'missing' | 'not-a-folder';

/** One repository of an imported workspace file, resolved locally. */
export interface ResolvedRepo {
  id: string;
  name: string;
  /** Relative path as written in the file. */
  path: string;
  role: string | null;
  defaultBranch: string | null;
  dependsOn: string[];
  status: ResolvedRepoStatus;
  resolvedPath: string | null;
}

export interface WorkspaceImportPreview {
  name: string;
  basePath: string;
  orchestration: { strategy: string; scope: string };
  repositories: ResolvedRepo[];
}

/** Repository structure saved in a template: no paths. */
export interface TemplateRepo {
  id: string;
  name: string;
  role: string | null;
  defaultBranch: string | null;
  dependsOn: string[];
}

export interface WorkspaceTemplate {
  id: string;
  name: string;
  repositories: TemplateRepo[];
  createdMs: number;
}

export interface TemplateLocation {
  id: string;
  path: string;
}

export interface PersistedTab {
  relativePath: string;
  tabOrder: number;
  cursorLine: number;
  cursorCol: number;
  isActive: boolean;
}

export interface DirtyBufferRecord {
  relativePath: string;
  content: string;
  baseModifiedMs: number | null;
  updatedAtMs: number;
}

export interface WorkspaceSessionState {
  workspace: WorkspaceRecord;
  tabs: PersistedTab[];
  dirtyBuffers: DirtyBufferRecord[];
}

export type ThemeMode = 'dark' | 'light';
/** Terminal colours: follow the app theme, or force dark / light. */
export type TerminalThemeSetting = 'match' | 'dark' | 'light';
export type SidebarPanelId = 'explorer' | 'search' | 'git' | 'github' | 'agents' | 'servers' | 'settings';

export type ServerEnvironment = 'development' | 'staging' | 'production' | 'custom';
export type SshAuthMode = 'agent' | 'key_path';

export interface ServerProfile {
  id: string;
  workspaceId: string | null;
  name: string;
  environment: ServerEnvironment;
  host: string;
  port: number;
  username: string;
  authMode: SshAuthMode;
  identityFilePath: string | null;
  defaultRemotePath: string;
  createdAtMs: number;
  updatedAtMs: number;
}

export interface ServerProfileInput {
  id: string | null;
  workspaceId: string | null;
  name: string;
  environment: ServerEnvironment;
  host: string;
  port: number;
  username: string;
  authMode: SshAuthMode;
  identityFilePath: string | null;
  defaultRemotePath: string;
}

export interface HostFingerprint {
  bits: number;
  sha256: string;
  keyType: string;
}

export interface HostVerificationResult {
  status: 'trusted' | 'unknown' | 'changed';
  host: string;
  port: number;
  fingerprint: HostFingerprint;
  observedEntryLine: string;
  expectedKey: string | null;
  actualKey: string | null;
}

export interface DiskMount {
  filesystem: string;
  fsType: string | null;
  mountPoint: string;
  totalBytes: number;
  usedBytes: number;
  availableBytes: number;
}

export interface LinuxMetricsSnapshot {
  cpuPct: number;
  memTotalBytes: number;
  memAvailableBytes: number;
  memFreeBytes: number;
  uptimeSecs: number;
  disks: DiskMount[];
  observedAtMs: number;
  stale: boolean;
}

export interface SftpEntry {
  name: string;
  remotePath: string;
  isDir: boolean;
  isSymlink: boolean;
  permissions: string;
  sizeBytes: number;
  modifiedLabel: string;
}

export interface SftpTransferResult {
  localPath: string;
  remotePath: string;
  bytesTransferred: number;
  atomicRename: boolean;
}

export interface AppSettings {
  theme: ThemeMode;
  editorFontSize: number;
  terminalFontSize: number;
  showTerminal: boolean;
  sidebarPanel: SidebarPanelId;
  lastWorkspacePath: string | null;
  terminalTheme: TerminalThemeSetting;
  agentWorkflow?: AgentWorkflowConfig;
}

export type AgentWorkflowProfile =
  | 'performance'
  | 'balanced'
  | 'economy'
  | 'precision'
  | 'manual'
  | 'custom'
  | 'max-savings'
  | 'max-capability';

export interface AgentWorkflowConfig {
  enabled: boolean;
  profile: AgentWorkflowProfile;
  antigravityPreferOrchestrator: boolean;
  antigravityModelHint: string;
  claudeSubagentHints: boolean;
  claudeFallbackModel: string | null;
  adaptiveEffort: boolean;
  httpMaxHistoryMessages: number;
  httpConciseSystemPrompt: boolean;
  compactSuggestPct: number;
}

export interface ProjectEnvConfig {
  name: string;
  kind: string;
  serverRef: string | null;
  branch: string | null;
  workflow: string | null;
  healthUrl: string | null;
  approvalRequired: boolean;
}

export interface ProjectConfigSummary {
  schemaVersion: number;
  projectName: string;
  repository: string | null;
  environments: ProjectEnvConfig[];
  untrustedWarnings: string[];
  agentWorkflow?: AgentWorkflowConfig | null;
  reviewPolicy?: RepoReviewPolicy | null;
}

export interface DirEntry {
  name: string;
  relativePath: string;
  isDir: boolean;
  isSymlink: boolean;
  sizeBytes: number | null;
}

export interface FileContent {
  relativePath: string;
  content: string;
  sizeBytes: number;
  modifiedMs: number | null;
}

/** Image or PDF bytes for the editor's media viewer (`read_media_file`). */
export interface MediaFile {
  relativePath: string;
  mimeType: string;
  dataBase64: string;
  sizeBytes: number;
}

export interface SaveResult {
  relativePath: string;
  sizeBytes: number;
  modifiedMs: number | null;
}

export interface WorkspaceFsEventPayload {
  paths: string[];
  kind: string;
}

export interface SearchMatch {
  relativePath: string;
  lineNumber: number;
  column: number;
  lineText: string;
  /** Set for workspace-wide search: the repository the match is in. */
  repoId?: string;
  repoName?: string;
}

export interface SearchResponse {
  matches: SearchMatch[];
  truncated: boolean;
  engine: string;
}

export interface GitFileChange {
  relativePath: string;
  indexStatus: string;
  worktreeStatus: string;
  staged: boolean;
  unstaged: boolean;
  untracked: boolean;
}

export interface GitStatusSummary {
  isRepo: boolean;
  branch: string | null;
  headSha: string | null;
  dirty: boolean;
  ahead: number;
  behind: number;
  entries: GitFileChange[];
}

export interface GitBranchInfo {
  name: string;
  headSha: string;
  upstream: string | null;
  isCurrent: boolean;
}

export interface GitFileDiff {
  relativePath: string;
  staged: boolean;
  originalContent: string;
  modifiedContent: string;
  isNewFile: boolean;
  isDeleted: boolean;
}

/** A worktree of one workspace repository (W6). */
export interface RepoWorktreeInfo {
  path: string;
  branch: string | null;
  isMain: boolean;
  /** Created by nostd for an agent session (`<repo>-wt-*`). */
  isAgent: boolean;
  /** A live agent session runs in it. */
  inUse: boolean;
  isDirty: boolean;
}

export interface GitWorktreeInfo {
  path: string;
  headSha: string | null;
  branch: string | null;
  isMain: boolean;
  isDetached: boolean;
  isDirty: boolean;
}

export type ExternalEditorId = 'vs-code' | 'zed';

export interface ExternalEditorInfo {
  id: ExternalEditorId;
  name: string;
  appPath: string;
  available: boolean;
}

export interface PtyDataPayload {
  sessionId: string;
  data: string;
}

export interface PtyExitPayload {
  sessionId: string;
  exitCode: number | null;
}

export interface AppErrorPayload {
  code: string;
  message: string;
  /** ARTIFACT_CONFLICT only: hash of the file on disk (null when it is gone). */
  currentHash?: string | null;
  /** GATES_UNMET only: the unmet workflow gates, one line each. */
  gates?: string[];
}

export interface AgentAccountProfile {
  id: string;
  provider: AgentProviderId;
  label: string;
  configDir: string | null;
  isDefault: boolean;
  /** Has a saved login; absent when nostd can't tell (default account, Antigravity). */
  signedIn?: boolean;
}

export interface GitHubRepoSlug {
  owner: string;
  repo: string;
}

/** GitHub repository of one workspace repository (W10); the remote URL is never returned. */
export interface RepoGitHubSlug {
  workspaceId: string;
  slug: GitHubRepoSlug | null;
  source: 'binding' | 'remote' | null;
}

export interface RepositoryBinding {
  workspaceId: string;
  owner: string;
  repo: string;
  source: string;
  updatedAtMs: number;
}

export interface GitHubRateLimitInfo {
  limit: number | null;
  remaining: number | null;
  resetEpoch: number | null;
}

export interface GitHubAuthStatus {
  authenticated: boolean;
  username: string | null;
  host: string;
  scopes: string[];
  message: string | null;
}

export interface GitHubRepoSummary {
  fullName: string;
  description: string | null;
  private: boolean;
  defaultBranch: string;
  htmlUrl: string;
  openIssuesCount: number;
  stargazersCount: number;
  forksCount: number;
  updatedAt: string;
}

export interface GitHubPullRequest {
  number: number;
  title: string;
  state: string;
  draft: boolean;
  author: string;
  headRef: string;
  baseRef: string;
  htmlUrl: string;
  createdAt: string;
  updatedAt: string;
  /** Set when merged (GitHub reports merged PRs with state `closed`). */
  mergedAt?: string | null;
}

/** A file changed by a pull request (names and line counts only). */
export interface GitHubPullFile {
  filename: string;
  status: string;
  additions: number;
  deletions: number;
}

export interface GitHubWorkflowRun {
  id: number;
  name: string;
  displayTitle: string | null;
  status: string;
  conclusion: string | null;
  event: string;
  headBranch: string | null;
  headSha: string;
  runNumber: number;
  htmlUrl: string;
  createdAt: string;
  updatedAt: string;
}

export interface GitHubJobStep {
  name: string;
  status: string;
  conclusion: string | null;
  number: number;
}

export interface GitHubWorkflowJob {
  id: number;
  name: string;
  status: string;
  conclusion: string | null;
  startedAt: string | null;
  completedAt: string | null;
  htmlUrl: string;
  steps: GitHubJobStep[];
}

export interface GitHubJobLogs {
  jobId: number;
  content: string;
  truncated: boolean;
  byteLen: number;
}

export interface GitHubApiResult<T> {
  data: T | null;
  etag: string | null;
  nextPage: number | null;
  rateLimit: GitHubRateLimitInfo;
  notModified: boolean;
}

export type AgentProviderId =
  | 'codex'
  | 'claude-terminal'
  | 'antigravity'
  | 'local'
  | 'openrouter'
  | 'openai-api'
  | 'anthropic-api';
export type AgentBillingMode = 'subscription' | 'api-metered' | 'local' | 'unknown';
export type AgentSessionState =
  | 'starting'
  | 'auth-required'
  | 'ready'
  | 'running'
  | 'awaiting-approval'
  | 'canceling'
  | 'failed'
  | 'closed';
export type PermissionDecision = 'allow-once' | 'allow-always' | 'deny';
export type AgentApprovalMode = 'ask' | 'auto';

export interface ProviderDescriptor {
  provider: AgentProviderId;
  displayName: string;
  transport: string;
  billingMode: AgentBillingMode;
  installed: boolean;
  enabled: boolean;
  binaryPath: string | null;
  disabledReason: string | null;
  complianceNote: string;
}

export interface ProviderKeyStatus {
  provider: AgentProviderId;
  configured: boolean;
  source: 'keychain' | 'env' | 'none';
  envVar: string;
}

export interface HttpModelInfo {
  id: string;
  name: string;
}

export interface OllamaConfigStatus {
  endpoint: string;
  reachable: boolean;
  models: HttpModelInfo[];
}

export interface PendingPermissionItem {
  sessionId: string;
  requestId: unknown;
  toolName: string;
  title: string;
}

export interface AgentSessionSummary {
  id: string;
  provider: AgentProviderId;
  billingMode: AgentBillingMode;
  approvalMode?: AgentApprovalMode;
  state: AgentSessionState;
  remoteSessionId: string | null;
  authMethods: string[];
  agentName: string | null;
  agentVersion: string | null;
  lastError: string | null;
  /** Shared with paired phones (ADR 0004); per chat, opt-in. */
  remoteShared?: boolean;
  /** Directory the agent runs in: the workspace root or an isolated worktree. */
  workdir?: string;
}

/** Where an agent session runs and how many files it has changed. */
export interface AgentSessionEnvironment {
  sessionId: string;
  workspaceRoot: string;
  workdir: string;
  isolated: boolean;
  isRepo: boolean;
  branch: string | null;
  changedFiles: number;
  host: string;
}

/** A conversation saved for resume after restart (listing entry). */
export interface AgentConversationSummary {
  id: string;
  provider: AgentProviderId;
  profileId: string | null;
  title: string;
  createdAtMs: number;
  updatedAtMs: number;
}

export interface ResumedConversation {
  summary: AgentSessionSummary;
  conversation: AgentConversationSummary;
  /** The frontend's saved user prompts for this session (opaque to the backend). */
  prompts: unknown;
}

export interface AgentEvent {
  sequence: number;
  method: string;
  payload: unknown;
}

export interface AgentSessionDetail {
  summary: AgentSessionSummary;
  events: AgentEvent[];
  pendingPermissions: PendingPermissionItem[];
  stderrPreview: string;
}

export interface AgentPromptResult {
  sessionId: string;
  state: AgentSessionState;
  result: unknown;
}

export interface GitHubWorkflowDef {
  id: number;
  name: string;
  path: string;
  state: string;
}

export interface GitHubEnvironment {
  id: number;
  name: string;
  protectedBranches: boolean;
  hasReviewers: boolean;
  htmlUrl: string;
}

export interface GitHubDeployment {
  id: number;
  environment: string;
  gitRef: string;
  task: string;
  creator: string;
  createdAt: string;
  updatedAt: string;
}

export interface DeploymentRecord {
  id: string;
  workspaceId: string;
  repoSlug: string;
  environment: string;
  gitRef: string;
  workflowId: string | null;
  action: string;
  status: string;
  approvedByUser: boolean;
  serverId: string | null;
  notes: string | null;
  createdAtMs: number;
}

export interface SystemdUnit {
  unit: string;
  load: string;
  active: string;
  sub: string;
  description: string;
}

export interface NginxStatus {
  installed: boolean;
  version: string | null;
  configValid: boolean;
  testOutput: string;
  enabledSites: string[];
}

export interface SslCertInfo {
  certName: string;
  domains: string;
  expiry: string;
}

export interface DockerContainer {
  id: string;
  name: string;
  image: string;
  state: string;
  status: string;
  ports: string;
}

export interface CronJob {
  schedule: string;
  command: string;
}

export interface DatabaseStatus {
  engine: string;
  version: string;
}

export interface FirewallStatus {
  backend: string;
  active: boolean;
  rules: string[];
}

export interface InfraSnapshot {
  serverId: string;
  systemd: SystemdUnit[];
  nginx: NginxStatus;
  sslCerts: SslCertInfo[];
  docker: DockerContainer[];
  cronJobs: CronJob[];
  databases: DatabaseStatus[];
  firewall: FirewallStatus;
  observedAtMs: number;
}

export interface InfraActionRequest {
  serverId: string;
  category: 'systemd' | 'nginx' | 'ssl' | 'docker' | 'firewall';
  action: string;
  target: string;
  approvedByUser: boolean;
  productionConfirmed: boolean;
  destructiveConfirmed: boolean;
}

export interface InfraActionOutcome {
  category: string;
  action: string;
  target: string;
  backupPath: string | null;
  output: string;
  status: string;
}

export interface InfraAuditRecord {
  id: string;
  serverId: string;
  category: string;
  action: string;
  target: string;
  environment: string;
  backupPath: string | null;
  approvedByUser: boolean;
  status: string;
  outputSummary: string;
  createdAtMs: number;
}

export type DiagnosticSourceKind = 'git_diff' | 'infra_logs' | 'job_logs' | 'custom';

export type PromptAttachmentMime =
  | 'image/png'
  | 'image/jpeg'
  | 'image/gif'
  | 'image/webp'
  | 'application/pdf';

/**
 * Binary file (image or PDF) attached to an agent prompt and sent as a native
 * content block. `data` is standard base64 without a `data:` prefix. Text-like
 * files are inlined into the prompt text instead.
 */
export interface PromptAttachment {
  name: string;
  mimeType: PromptAttachmentMime;
  data: string;
}

export interface DiagnosticAttachment {
  id: string;
  label: string;
  sourceKind: DiagnosticSourceKind;
  sanitizedContent: string;
  byteLen: number;
  redactedCount: number;
  truncated: boolean;
  /** Log lines left out by the error-focused excerpt (0 = nothing dropped). */
  omittedLines: number;
}

export interface ProposedPatch {
  id: string;
  title: string;
  unifiedDiff: string;
  targetFileHint: string | null;
}

export interface ProposedCommand {
  id: string;
  command: string;
  privileged: boolean;
  requiresReview: boolean;
}

export interface ProposedFixPlan {
  patches: ProposedPatch[];
  commands: ProposedCommand[];
}

export interface ResourceBudgetLimits {
  maxPtySessions: number;
  maxAgentSessions: number;
  warningRssMib: number;
  maxRssMib: number;
}

export interface RuntimeBudgetSnapshot {
  pid: number;
  rssBytes: number;
  cpuPercent: number;
  activePtyCount: number;
  activeAgentCount: number;
  budgetStatus: 'ok' | 'warning' | 'exceeded';
  limits: ResourceBudgetLimits;
}

export interface LspServerStatus {
  id: string;
  language: string;
  binary: string;
  installed: boolean;
  binaryPath: string | null;
  transport: string;
}

export interface RemoteReconnectCheck {
  bufferKey: string;
  conflict: boolean;
  resolution: 'clean_reload' | 'preserve_dirty_draft' | 'manual_diff_required';
}

export interface LspDiagnostic {
  fileUri: string;
  severity: number;
  line: number;
  character: number;
  endLine: number;
  endCharacter: number;
  message: string;
  source: string | null;
}

export interface LspSessionInfo {
  serverId: string;
  language: string;
  workspaceRoot: string;
  initialized: boolean;
  diagnosticCount: number;
}

export interface LspCompletionItem {
  label: string;
  detail: string | null;
  insertText: string | null;
  kind: number | null;
}

export interface LspHoverResult {
  contents: string;
}

export interface WorkflowDagNode {
  id: string;
  name: string;
  needs: string[];
}

export interface WorkflowYamlDiagnostic {
  file: string;
  line: number;
  severity: string;
  message: string;
}

export interface WorkflowAnalysis {
  file: string;
  jobs: WorkflowDagNode[];
  diagnostics: WorkflowYamlDiagnostic[];
}

export interface ExtensionCapabilities {
  workspaceRead: string[];
  workspaceWrite: string[];
  commandsAllowlist: string[];
  networkHosts: string[];
  uiPanels: string[];
}

export interface ExtensionLimits {
  maxMemoryMb: number;
  maxExecutionMs: number;
}

export interface ExtensionRecord {
  id: string;
  name: string;
  version: string;
  runtime: string;
  entrypoint: string | null;
  manifestPath: string;
  capabilities: ExtensionCapabilities;
  limits: ExtensionLimits;
  valid: boolean;
  validationError: string | null;
  enabled: boolean;
}

// --- Code review (user-triggered, read-only) ---

export type ReviewDiffScope = 'workingTree' | 'staged' | 'branch';
export type ReviewDepth = 'light' | 'standard' | 'focused' | 'deep';
export type ReviewSeverity = 'critical' | 'high' | 'medium' | 'low' | 'info';
export type ReviewCategory =
  | 'requirements'
  | 'quality'
  | 'security'
  | 'performance'
  | 'maintainability'
  | 'tests'
  /** Task-linked reviews only (SC-11). */
  | 'requirementsAlignment';

export interface ReviewRequestInput {
  scope: ReviewDiffScope;
  /** Base branch for 'branch' scope (pull request reviews). */
  baseRef?: string | null;
  depth: ReviewDepth;
  requirements?: string | null;
  validationSummary?: string | null;
  excludes?: string[] | null;
}

export interface ReviewRequest {
  prompt: string;
  branch: string | null;
  files: string[];
  diffBytes: number;
  truncated: boolean;
  /** Changed files the reviewer was not shown; a commit still includes them. */
  unreviewedFiles?: string[];
  /** Git tree id of the full change set; binds an approval to what was reviewed. */
  treeId: string | null;
  /** Set when the session's task has an approved linked spec (SC-11). */
  taskLink?: ReviewTaskLink | null;
}

/** What a task-linked review was built from (SC-11); stored with the run. */
export interface ReviewTaskLink {
  taskId: string;
  taskRunId: string;
  specId: string;
  specRevisionHash: string;
  planRevisionHash: string | null;
  /** The only requirement ids a finding may carry. */
  requirementIds: string[];
  /** Review-stage context package (SC-09), when built. */
  packageId: string | null;
}

/** +/- lines of one changed file (W9 combined review). */
export interface ReviewFileStat {
  path: string;
  additions: number;
  deletions: number;
}

/** A session's uncommitted change set as per-file counts. */
export interface ReviewDiffStat {
  branch: string | null;
  files: ReviewFileStat[];
}

export interface ReviewPublishResult {
  branch: string;
  url: string;
}

/** SC-16: a PR, commit or CI run recorded from an approved task review. */
export type TaskLinkKind = 'pull_request' | 'ci_run' | 'commit';

export interface TaskLink {
  id: string;
  taskId: string;
  taskKey: string;
  taskTitle: string;
  specId: string | null;
  specKey: string | null;
  kind: TaskLinkKind;
  /** The URL, or the commit sha for `commit`. */
  url: string;
  repoId: string;
  reviewRunId: string | null;
  createdMs: number;
}

export interface CiRecordResult {
  result: 'pass' | 'fail' | 'error';
  commitSha: string;
  runCount: number;
  evidence: EvidenceRow[];
}

export interface ReviewCommitResult {
  sha: string;
  branch: string | null;
}

export interface ReviewFinding {
  id: string;
  severity: ReviewSeverity;
  category: ReviewCategory;
  title: string;
  file: string | null;
  line: number | null;
  detail: string;
  suggestion: string | null;
  /** Requirement ids of a task-linked review (SC-11); absent otherwise. */
  requirementIds?: string[];
}

export interface ReviewCategorySummary {
  category: ReviewCategory;
  status: 'passed' | 'findings' | 'notChecked' | 'notApplicable';
  count: number;
}

export interface ReviewReport {
  verdict: 'approve' | 'changesRequested' | 'unknown';
  summary: string;
  findings: ReviewFinding[];
  categories: ReviewCategorySummary[];
  parseError: string | null;
  /** Lenient-parse notes, e.g. dropped unknown requirement ids (SC-11). */
  diagnostics?: string[];
}

/** `review:` section of a repository's nostd.yaml (untrusted; can only tighten review). */
export interface RepoReviewPolicy {
  minSeverity: ReviewSeverity | null;
  exclude: string[];
  requireHumanApproval: boolean;
}

// SC-07: opt-in context index.

export type ContextIndexState =
  | 'not_indexed'
  | 'indexing'
  | 'ready'
  | 'stale'
  | 'failed'
  | 'canceled';

export interface ContextRepoIndexStatus {
  repoId: string;
  name: string;
  enabled: boolean;
  status: ContextIndexState;
  fileCount: number;
  chunkCount: number;
  generation: number;
  lastScanMs: number | null;
  message: string | null;
  /** Operation of the queued or running job, if any. */
  opId: string | null;
  queued: boolean;
  filesDone: number;
  filesTotal: number;
}

export interface ContextIndexStatus {
  workspaceId: string;
  repos: ContextRepoIndexStatus[];
  storageWarning: string | null;
}

export interface ContextIndexProgress {
  opId: string;
  sequence: number;
  workspaceId: string;
  repoId: string;
  phase: 'indexing' | 'updated' | 'ready' | 'canceled' | 'failed';
  filesDone: number;
  filesTotal: number;
  message: string | null;
}

export interface ContextSearchHit {
  repoId: string;
  relativePath: string;
  startLine: number;
  endLine: number;
  snippetStartLine: number;
  snippet: string;
  /** SQLite FTS5 bm25: lower (more negative) is a better match. */
  bm25: number;
  /** Characters / 4; an estimate, not a tokenizer count. */
  estimatedTokens: number;
}

// SC-03: review evidence persisted in SQLite.
export type ReviewFindingStatus = 'open' | 'resolved' | 'dismissed';
export type ReviewApprovalDecision = 'approved' | 'rejected';

export interface ReviewFindingRow {
  runId: string;
  findingId: string;
  severity: ReviewSeverity;
  category: string;
  file: string | null;
  line: number | null;
  title: string;
  status: ReviewFindingStatus;
  dismissalReason: string | null;
  updatedMs: number;
}

/**
 * A stored review run. `run` is the frontend `ReviewRun` document (see
 * `src/stores/review.ts`) with dismissed ids rebuilt from the finding rows.
 */
export interface ReviewRunRecord<Run = unknown> {
  run: Run;
  taskRunId: string | null;
  findings: ReviewFindingRow[];
}

export interface ReviewApprovalRow {
  id: string;
  runId: string;
  treeId: string;
  decision: ReviewApprovalDecision;
  decidedMs: number;
  consumedMs: number | null;
  targetRef: string | null;
  /** SC-11 extended fingerprint of a task-linked approval. */
  specRevisionHash?: string | null;
  planRevisionHash?: string | null;
  targetBranch?: string | null;
  taskBound?: boolean;
}

export interface ReviewLegacyImportCounts {
  imported: number;
  skipped: number;
  rejected: number;
  /** Positions (in the sent array) of the rejected rows. */
  rejectedIndexes: number[];
}

// SC-08: deterministic retrieval and context packages.

export type ContextPurpose = 'research' | 'implement' | 'validate' | 'review' | 'handoff';

/** The existing execution strategy values (`custom` is sent as `balanced`). */
export type ContextStrategy = 'performance' | 'balanced' | 'economy' | 'precision' | 'manual';

export type ContextReasonCode =
  | 'lexical_match'
  | 'path_match'
  | 'explicit_path'
  | 'changed_file'
  | 'diagnostic'
  | 'required_instruction'
  | 'required_requirement'
  | 'required_acceptance_criterion';

export interface ContextRequest {
  workspaceId: string;
  repoIds: string[];
  taskId?: string | null;
  purpose: ContextPurpose;
  query: string;
  budgetTokens?: number | null;
  strategy: ContextStrategy;
  /** Repository-relative paths. */
  explicitPaths: string[];
  includeDiff: boolean;
  /** Client id; cancel with `contextIndexCancel(opId)`. */
  opId?: string | null;
}

export interface ContextEvidence {
  repoId: string;
  relativePath: string;
  startLine: number;
  endLine: number;
  contentHash: string;
  reasonCodes: ContextReasonCode[];
  /** Characters / 4; an estimate. */
  estimatedTokens: number;
  stale: boolean;
  /** `spec`: a requirement / acceptance-criterion line of spec.md (SC-09). */
  kind: 'instruction' | 'code' | 'diff' | 'spec' | 'memory';
  category: 'instructions' | 'code' | 'tests_contracts' | 'diff_diagnostics' | 'spec';
}

export interface ContextCategoryUse {
  allocated: number;
  used: number;
}

/** Package manifest: metadata only, never source bodies. */
export interface ContextManifest {
  packageId: string;
  digest: string;
  createdAtMs: number;
  workspaceId: string;
  repoIds: string[];
  taskId: string | null;
  purpose: ContextPurpose;
  strategy: ContextStrategy;
  query: string;
  explicitPaths: string[];
  includeDiff: boolean;
  evidence: ContextEvidence[];
  estimatedTokens: number;
  budget: number;
  tokenizerId: string;
  warnings: string[];
  excludedCounts: Record<string, number>;
  allocation: Record<string, ContextCategoryUse>;
  heads: Record<string, string | null>;
  /** Set for task stage packages (SC-09); part of the digest. */
  taskContext?: TaskContextMeta;
}

/** SC-09 stages; each maps to a retrieval purpose in Rust. */
export type TaskContextStage = 'specify' | 'plan' | 'implement' | 'validate' | 'review' | 'converge';

export interface TaskContextMeta {
  taskId: string;
  stage: TaskContextStage;
  specId: string | null;
  specRevisionHash: string | null;
  planRevisionHash: string | null;
  requirementIds: string[];
  specApproved: boolean;
}

export type ContextPreviewStatus = 'ok' | 'stale' | 'missing' | 'denied' | 'secret';

export interface ContextPreviewItem extends ContextEvidence {
  status: ContextPreviewStatus;
  body: string | null;
}

export interface ContextPackagePreview {
  manifest: ContextManifest;
  items: ContextPreviewItem[];
}

export interface ContextPackageSummary {
  packageId: string;
  digest: string;
  createdAtMs: number;
  taskId: string | null;
  purpose: string;
  strategy: string;
  repoIds: string[];
  estimatedTokens: number;
  budget: number;
  evidenceCount: number;
  warningCount: number;
}

// Native specifications (SC-04).
export type SpecState = 'draft' | 'clarifying' | 'awaiting_approval' | 'approved' | 'superseded' | 'archived';
export type SpecFileKind = 'spec.md' | 'plan.md' | 'tasks.md' | 'acceptance.md' | 'decisions.md';
export type ClarificationStatus = 'open' | 'answered' | 'assumed' | 'blocking';

export interface SpecSummary {
  id: string;
  workspaceId: string;
  homeRepoId: string;
  specKey: string;
  title: string;
  state: SpecState;
  currentRevision: number;
  relDir: string;
  archived: boolean;
  missing: boolean;
  requirementCount: number;
  openQuestionCount: number;
  createdMs: number;
  updatedMs: number;
  /** `speckit` = imported Spec Kit feature folder (read-only, SC-05). */
  sourceKind: SpecSourceKind;
}

export type SpecSourceKind = 'native' | 'speckit';

export interface SpecPage {
  specs: SpecSummary[];
  total: number;
  nextOffset: number | null;
}

export interface SpecListFilter {
  query?: string | null;
  state?: SpecState | null;
  includeArchived?: boolean;
  homeRepoId?: string | null;
}

export interface SpecFileContent {
  file: SpecFileKind;
  content: string;
  hash: string;
  sizeBytes: number;
  utf8: boolean;
}

export interface SpecDiagnostic {
  severity: 'info' | 'warning';
  code: string;
  message: string;
  line: number | null;
}

export interface SpecRequirement {
  key: string;
  text: string;
  line: number;
}

export interface SpecAcceptanceCriterion {
  key: string;
  requirementKey: string | null;
  text: string;
  mandatory: boolean;
  line: number;
}

export interface SpecClarification {
  key: string;
  question: string;
  options: string[];
  answer: string | null;
  status: ClarificationStatus;
  answerSource: 'file' | 'local' | null;
  updatedMs: number;
}

export interface SpecRevision {
  revision: number;
  file: SpecFileKind;
  sha256: string;
  parentRevision: number | null;
  createdMs: number;
  note: string | null;
}

export interface SpecDetail extends SpecSummary {
  homeRepoName: string | null;
  files: SpecFileContent[];
  sections: Array<{ heading: string; known: boolean; line: number }>;
  requirements: SpecRequirement[];
  acceptanceCriteria: SpecAcceptanceCriterion[];
  clarifications: SpecClarification[];
  diagnostics: SpecDiagnostic[];
  revisions: SpecRevision[];
  allowedTransitions: SpecState[];
  linkedTasks: Array<{ id: string; stableKey: string; title: string }>;
  speckit: SpeckitSpecInfo | null;
  /** Current plan revision (SC-06), when plan.md was ever indexed. */
  plan: Plan | null;
  /** Spec and plan approvals, newest first (superseded ones included). */
  approvals: ApprovalRecord[];
  /** Why an earlier approval of this spec no longer applies. */
  staleReason: string | null;
}

// Plans, approvals, workflow modes, gates and stages (SC-06).
export type PlanState = 'draft' | 'analyzing' | 'awaiting_approval' | 'approved' | 'stale' | 'superseded';
export type WorkflowMode = 'direct' | 'plan_first' | 'spec_lean' | 'spec_full';
export type StageName =
  | 'specify'
  | 'clarify'
  | 'plan'
  | 'tasks'
  | 'analyze'
  | 'implement'
  | 'validate'
  | 'review'
  | 'converge';
export type StageState = 'pending' | 'running' | 'completed' | 'skipped' | 'failed';

export interface Plan {
  id: string;
  specId: string;
  revision: number;
  contentHash: string;
  /** The spec.md hash this revision was written against. */
  specRevisionHash: string;
  state: PlanState;
  stateReason: string | null;
  createdMs: number;
}

export interface PlanView {
  specId: string;
  current: Plan | null;
  revisions: Plan[];
  content: string | null;
  hash: string | null;
}

export interface ApprovalRecord {
  id: string;
  targetKind: 'spec' | 'plan';
  targetId: string;
  fingerprint: string;
  specFingerprint: string | null;
  decision: 'approved' | 'rejected';
  note: string | null;
  decidedMs: number;
  supersededMs: number | null;
  supersededReason: string | null;
}

export interface WorkflowGate {
  key: string;
  label: string;
  met: boolean;
  detail: string;
}

export interface TaskGates {
  mode: WorkflowMode;
  gates: WorkflowGate[];
}

export interface StageRun {
  id: string;
  taskId: string;
  runId: string | null;
  stage: StageName;
  state: StageState;
  skippedReason: string | null;
  sequence: number;
  startedMs: number;
  endedMs: number | null;
}

export interface SpeckitSpecInfo {
  changedOnDisk: boolean;
  files: Array<{ relPath: string; currentHash: string | null; indexedHash: string | null }>;
}

// Spec Kit discovery and import (SC-05). Read-only; nothing is written to the repo.
export type SpeckitVerdict = 'supported' | 'partial' | 'unsupported';
export type SpeckitFileStatus = 'ok' | 'too_large' | 'symlink' | 'not_a_file';

export interface SpeckitFile {
  name: string;
  relPath: string;
  sizeBytes: number;
  sha256: string | null;
  status: SpeckitFileStatus;
}

export interface SpeckitFeature {
  name: string;
  relDir: string;
  verdict: SpeckitVerdict;
  files: SpeckitFile[];
  otherFiles: string[];
  active: boolean;
  diagnostics: SpecDiagnostic[];
}

export interface SpeckitDiscovery {
  repoId: string;
  specifyDir: boolean;
  scriptsDir: boolean;
  templatesDir: boolean;
  constitution: { sizeBytes: number; sha256: string | null; status: SpeckitFileStatus } | null;
  featureJson: {
    sizeBytes: number;
    valid: boolean;
    featureDirectory: string | null;
    resolvedRelDir: string | null;
    featureDirectoryValid: boolean;
    unknownFields: Array<{ key: string; raw: string }>;
  } | null;
  integrationJson: { sizeBytes: number; valid: boolean; topLevelKeys: string[] } | null;
  bugs: string[];
  assessments: string[];
  specsDir: boolean;
  features: SpeckitFeature[];
  skippedSymlinks: string[];
  truncated: boolean;
  cli: { status: 'not_installed' | 'ok' | 'failed' | 'timeout'; output: string | null };
  verdict: SpeckitVerdict;
  diagnostics: SpecDiagnostic[];
}

export type SpeckitIdKind = 'requirement' | 'acceptance' | 'task';
export type SpeckitPatternOrigin = 'native' | 'convention' | 'custom';

export interface SpeckitIdPattern {
  prefix: string;
  minDigits: number;
  kind: SpeckitIdKind;
  origin?: SpeckitPatternOrigin;
}

export interface SpeckitFeaturePreview {
  relDir: string;
  title: string;
  importable: boolean;
  status: 'new' | 'unchanged' | 'changed';
  existingSpecId: string | null;
  counts: Array<{ prefix: string; kind: SpeckitIdKind; origin: SpeckitPatternOrigin; count: number }>;
  files: SpeckitFile[];
  conflicts: Array<{ relPath: string; indexedHash: string; currentHash: string | null }>;
  diagnostics: SpecDiagnostic[];
}

export interface SpeckitImportPreview {
  features: SpeckitFeaturePreview[];
  patterns: SpeckitIdPattern[];
  patternsDigest: string;
}

export interface SpeckitImported {
  relDir: string;
  specId: string;
  changed: boolean;
}

export interface SpecExport {
  dirName: string;
  files: Array<{ name: string; content: string }>;
}

// SC-10: validation commands, evidence, waivers and coverage.

/** One `validation:` entry of a repository's nostd.yaml (untrusted). */
export interface ValidationCommand {
  id: string;
  /** Exact argv; the program is first. Never a shell string. */
  run: string[];
  timeoutS: number;
  /** The program was found in a known location. */
  available: boolean;
}

export interface RepoValidation {
  repoId: string;
  configFound: boolean;
  commands: ValidationCommand[];
  /** Why entries were dropped. */
  rejected: string[];
}

export type EvidenceKind = 'validation_command' | 'manual' | 'review' | 'ci';
export type EvidenceResult = 'pass' | 'fail' | 'error';
export type WaiverKind = 'waived' | 'not_applicable';
export type CoverageState = 'unverified' | 'verified' | 'failed' | 'stale' | 'waived' | 'not_applicable';

export interface EvidenceRow {
  id: string;
  specId: string;
  taskId: string | null;
  criterionKey: string | null;
  requirementKey: string | null;
  repoId: string;
  runId: string | null;
  kind: EvidenceKind;
  commandId: string | null;
  result: EvidenceResult;
  treeId: string | null;
  specRevisionHash: string;
  observedMs: number;
  /** Bounded, redacted output excerpt. */
  outputRef: string | null;
  note: string | null;
  recordedBy: string;
  /** Canonical path of the linked worktree it ran in (null: repository root). */
  location: string | null;
  /** Why the row can never verify (e.g. no Git tree id). */
  unverifiedReason: string | null;
}

export interface WaiverRow {
  id: string;
  specId: string;
  requirementKey: string | null;
  criterionKey: string | null;
  kind: WaiverKind;
  reason: string;
  specRevisionHash: string;
  createdMs: number;
}

export interface CriterionCoverage {
  key: string;
  requirementKey: string | null;
  text: string;
  mandatory: boolean;
  state: CoverageState;
  /** Why unverified / stale, when known (e.g. "worktree removed"). */
  reason: string | null;
  evidenceIds: string[];
}

export interface RequirementCoverage {
  key: string;
  text: string;
  state: CoverageState;
  criteria: CriterionCoverage[];
}

export interface CoverageSummary {
  applicable: number;
  verified: number;
  failed: number;
  stale: number;
  waived: number;
  unverified: number;
  notApplicable: number;
}

export interface TraceabilityView {
  specId: string;
  specKey: string;
  specRevisionHash: string | null;
  coverage: {
    requirements: RequirementCoverage[];
    unlinkedCriteria: CriterionCoverage[];
    summary: CoverageSummary;
  };
  evidence: EvidenceRow[];
  waivers: WaiverRow[];
  currentTrees: Record<string, string | null>;
}

export interface ValidationRunResult {
  argv: string[];
  location: 'repo_root' | 'run_worktree';
  exitCode: number | null;
  timedOut: boolean;
  canceled: boolean;
  result: EvidenceResult;
  durationMs: number;
  /** Last 64 KiB, redacted. */
  output: string;
  evidence: EvidenceRow[];
}

// SC-11: drift propagation (computed from hashes in Rust).

export type DriftEntity = 'spec' | 'plan' | 'task' | 'evidence' | 'review' | 'run';
export type DriftRemediation = 're_approve' | 're_run_validation' | 're_review';

export interface DriftItem {
  entity: DriftEntity;
  id: string;
  label: string;
  /** requirements_changed, spec_missing, plan_changed, plan_missing, source_changed, source_unknown, base_changed, base_unknown */
  reason: string;
  detail: string;
  remediation: DriftRemediation;
}

// ---------------------------------------------------------------------------
// Optional Spec Kit CLI actions (SC-13)

/** `--force` is never sent; the backend refuses it. */
export type SpeckitAction =
  | { kind: 'init_here'; integration: string }
  | { kind: 'integration_upgrade'; integration: string }
  | { kind: 'integration_status' };

export interface SpeckitAffectedPath {
  path: string;
  exists: boolean;
  dirty: boolean;
  /** Gitignored: contents are hashed and Run needs an acknowledgement. */
  ignored: boolean;
}

export interface SpeckitActionPreview {
  previewId: string;
  action: SpeckitAction['kind'];
  argv: string[];
  /** Resolved binary; null = not installed (Run disabled). */
  binary: string | null;
  paths: SpeckitAffectedPath[];
  requiresAck: boolean;
  blocked: boolean;
  blockReason: string | null;
  expiresMs: number;
}

export interface SpeckitActionResult {
  argv: string[];
  exitCode: number | null;
  timedOut: boolean;
  canceled: boolean;
  output: string;
  changedPaths: string[];
  unexpectedPaths: string[];
  verdict: SpeckitVerdict;
  /** The expected artifacts exist (exit 0 alone is never success). */
  success: boolean;
  message: string;
}

// ---------------------------------------------------------------------------
// Approved engineering memory and checkpoints (SC-14)

export type MemoryKind = 'decision' | 'convention' | 'fact' | 'blocker' | 'checkpoint' | 'review_finding';
export type MemoryOrigin = 'user' | 'agent_proposal' | 'review' | 'task';
export type MemoryStatus = 'pending' | 'approved' | 'rejected' | 'stale' | 'superseded';

export interface MemorySourceFile {
  repoId: string;
  path: string;
  startLine: number;
  endLine: number;
  contentHash: string;
}

export interface CheckpointFacts {
  taskTitle: string;
  requirementKeys: string[];
  changeSet: { repoId: string; treeId: string | null }[];
  validation: { label: string; result: string }[];
  blockers: string[];
  nextSteps: string;
}

export interface MemorySourceRefs {
  files: MemorySourceFile[];
  taskId: string | null;
  reviewRunId: string | null;
  checkpoint?: CheckpointFacts;
}

export interface MemoryRecord {
  id: string;
  workspaceId: string;
  repoId: string | null;
  kind: MemoryKind;
  body: string;
  sourceRefs: MemorySourceRefs;
  origin: MemoryOrigin;
  status: MemoryStatus;
  statusReason: string | null;
  supersedesId: string | null;
  createdMs: number;
  updatedMs: number;
  expiresMs: number | null;
}

export interface MemoryInput {
  repoId?: string | null;
  kind: Exclude<MemoryKind, 'checkpoint'>;
  body: string;
  files?: { repoId: string; path: string; startLine: number; endLine: number }[];
  taskId?: string | null;
  reviewRunId?: string | null;
  /** true: pending until approved (proposal from a review finding or task; origin `review` / `task`). */
  propose?: boolean;
  expiresMs?: number | null;
}

export interface MemoryWithConflicts {
  memory: MemoryRecord;
  /** Approved records with the same kind and an overlapping source range. */
  conflicts: MemoryRecord[];
}

export interface SnapshotRestore {
  checkpoint: MemoryRecord | null;
  staleItems: string[];
}

// Remote session control (ADR 0004)
export type RemoteScope = 'view' | 'control';

export interface RemoteDevice {
  id: string;
  name: string;
  scope: RemoteScope;
  createdMs: number;
  lastSeenMs: number | null;
}

export interface RemoteSettings {
  enabled: boolean;
  port: number;
  publicUrl: string | null;
}

export type RemoteAction = 'prompt' | 'stop' | 'allow' | 'deny';

/** Something a paired phone did (ADR 0004, RC-2). */
export interface RemoteAuditEntry {
  id: number;
  createdMs: number;
  deviceId: string;
  deviceName: string;
  sessionId: string;
  action: RemoteAction;
  detail: string;
}

export interface RemoteStatus {
  settings: RemoteSettings;
  listeningPort: number | null;
  serveCommand: string;
  devices: RemoteDevice[];
  pairingActive: boolean;
  recentActions: RemoteAuditEntry[];
}

/** A prompt a phone sent; the desktop adds it to the chat. */
export interface RemotePromptEvent {
  sessionId: string;
  promptId: number;
  afterSequence: number;
  text: string;
  deviceName: string;
}

export interface RemotePermissionAnsweredEvent {
  sessionId: string;
  requestId: unknown;
  allowed: boolean;
  deviceName: string;
}

export interface RemotePairingTicket {
  code: string;
  url: string;
  qrSvg: string;
  expiresInMs: number;
  /** The phone address the QR points at (saved, or just found via Tailscale). */
  publicUrl: string;
}
