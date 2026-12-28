export interface WorkspaceConfig {
  projectRoot: string | null;
  ueRootOverride: string | null;
  projectConfigPath?: string | null;
}

export type WorkspaceTarget =
  | {
      kind: "local";
      rootPath: string;
      ueRootOverride?: string | null;
      projectConfigPath?: string | null;
    }
  | {
      kind: "ssh";
      host: string;
      user: string;
      port?: number | null;
      identityFile: string;
      remoteCwd: string;
    }
  | {
      kind: "codex_cloud";
      envId: string;
      label: string;
    };

export type WorkspaceKind = WorkspaceTarget["kind"];

export interface WorkspaceEntry {
  id: string;
  name: string;
  color: string;
  pinned: boolean;
  target: WorkspaceTarget;
  createdAtMs: number;
  lastUsedAtMs: number;
}

export interface WorkspaceListResponse {
  activeWorkspaceId: string;
  workspaces: WorkspaceEntry[];
  snapshots: WorkspaceSnapshot[];
}

export interface SaveWorkspaceRequest {
  id?: string | null;
  name?: string | null;
  color?: string | null;
  pinned?: boolean | null;
  target: WorkspaceTarget;
  activate?: boolean;
}

export interface ProjectDefaultsConfig {
  coderName: string;
  coderRole: string;
  reviewerName: string;
  reviewerRole: string;
  coderInstructions: string;
  defaultInstructions: string;
  sampleIssues: Array<{
    title: string;
    description: string;
    labels: string[];
  }>;
}

export interface EngineProjectConfig {
  enabled: boolean | null;
  uprojectFile: string | null;
  editorTarget: string | null;
  gameTarget: string | null;
  serverTarget: string | null;
  engineCandidates: string[];
  typescriptDir: string;
  typeDefFile: string;
  tsVersionsFile: string | null;
  editorTypingEndpoint: string | null;
  editorTypingPayload: string | null;
}

export interface VcsProjectConfig {
  svnAutoExcludePluginWin64: boolean;
}

export interface GuardrailsConfig {
  protectedPathFragments: string[];
}

export interface RuntimeOverridesConfig {
  cliCandidates: Record<string, string[]>;
  npmRegistryByScope: Record<string, string>;
  remoteUpdateCommands: Record<string, string>;
}

export interface CustomTaskConfig {
  id: string;
  name: string;
  description: string;
  category: TaskCategory;
  mode: TaskMode;
  sourceBat: string | null;
  commandPreview: string | null;
  conflictGroup: string | null;
  requiresUe: boolean;
  params: TaskParamDef[];
  steps: Array<{
    label: string;
    program: string;
    args: string[];
    cwd: string | null;
    env: Record<string, string>;
    detached: boolean;
  }>;
}

export interface ProjectConfig {
  appTitle: string;
  projectName: string;
  issuePrefix: string;
  remoteRunsDir: string;
  defaultProjectCandidates: string[];
  presetLabels: string[];
  defaults: ProjectDefaultsConfig;
  engine: EngineProjectConfig;
  vcs: VcsProjectConfig;
  guardrails: GuardrailsConfig;
  runtimes: RuntimeOverridesConfig;
  customTasks: CustomTaskConfig[];
}

export interface GitStatusInfo {
  available: boolean;
  branch: string;
  shortSha: string;
  lastSubject: string;
  dirtyCount: number;
}

export interface SvnConflictEntry {
  path: string;
  kind: "text" | "property" | "tree" | "mixed" | string;
  detail: string | null;
}

export interface SvnStatusInfo {
  available: boolean;
  revision: string;
  url: string;
  lastAuthor: string;
  lastDate: string;
  conflicts: SvnConflictEntry[];
}

export interface WorkspaceHealth {
  hasUproject: boolean;
  hasUnrealEditor: boolean;
  hasUbt: boolean;
  hasTsPackage: boolean;
  hasGit: boolean;
  hasSvn: boolean;
  editorRunning: boolean;
}

export interface WorkspaceSnapshot {
  workspaceId: string;
  workspaceName: string;
  workspaceColor: string;
  workspaceTarget: WorkspaceTarget;
  projectRoot: string;
  uprojectName: string | null;
  ueRoot: string;
  ueAutoDetected: boolean;
  engineAssociation: string | null;
  health: WorkspaceHealth;
  git: GitStatusInfo;
  svn: SvnStatusInfo;
  projectConfig: ProjectConfig;
  projectConfigSource: string | null;
}

export type TaskCategory =
  | "core"
  | "pipeline"
  | "launch"
  | "script"
  | "build"
  | "maintenance"
  | "bat_script";

export type TaskMode = "foreground" | "detached";

export interface TaskParamDef {
  key: string;
  label: string;
  placeholder: string;
  defaultValue: string;
  kind: "text" | "boolean";
}

export interface TaskDefinition {
  id: string;
  name: string;
  description: string;
  category: TaskCategory;
  mode: TaskMode;
  sourceBat: string | null;
  commandPreview: string;
  conflictGroup: string | null;
  requiresUe: boolean;
  params: TaskParamDef[];
  stepLabels: string[];
}

export interface TaskCatalogResponse {
  tasks: TaskDefinition[];
  discoveredBats: TaskDefinition[];
}

export interface RunTaskRequest {
  taskId: string;
  params: Record<string, string>;
  workspaceId?: string | null;
}

export type TaskRunStatus =
  | "running"
  | "succeeded"
  | "failed"
  | "cancelled"
  | "launched";

export interface LogLine {
  seq: number;
  timestampMs: number;
  stream: "stdout" | "stderr" | "system";
  text: string;
}

export interface TaskRunSummary {
  runId: string;
  workspaceId?: string | null;
  workspaceName?: string | null;
  taskId: string;
  taskName: string;
  status: TaskRunStatus;
  startedAtMs: number;
  endedAtMs: number | null;
  exitCode: number | null;
  currentStep: number;
  totalSteps: number;
  currentStepLabel: string;
  logs: LogLine[];
}

export type TaskStreamEvent =
  | { type: "runStarted"; run: TaskRunSummary }
  | {
      type: "stepChanged";
      runId: string;
      stepIndex: number;
      totalSteps: number;
      label: string;
    }
  | { type: "logAppended"; runId: string; line: LogLine }
  | {
      type: "runFinished";
      runId: string;
      status: TaskRunStatus;
      exitCode: number | null;
      endedAtMs: number;
    };

// ==================== ADE (Agent Development Environment) ====================

export type AppSpace = "projects" | "board" | "agents" | "workbench";

export type IssueStatus =
  | "backlog"
  | "todo"
  | "in_progress"
  | "in_review"
  | "blocked"
  | "done"
  | "cancelled";

export type IssueStatusCategory = "unstarted" | "started" | "done" | "closed";

export type IssuePriority = "urgent" | "high" | "medium" | "low" | "none";

export type AgentProvider =
  | "cursor"
  | "codex"
  | "antigravity"
  | "gemini"
  | "codebuddy"
  | "claude"
  | "opencode"
  | "custom";

export interface RuntimeInfo {
  provider: AgentProvider;
  displayName: string;
  commandName: string;
  available: boolean;
  resolvedPath: string | null;
  versionHint: string | null;
}

export interface SshTargetConfig {
  enabled: boolean;
  host: string;
  user: string;
  port: number | null;
  identityFile: string;
  remoteCwd: string;
}

export interface CodexCloudConfig {
  enabled: boolean;
  envId: string;
  label: string;
}

export interface CodexCloudEnvironment {
  id: string;
  name: string;
  isOwner: boolean;
  isDefault: boolean;
  repositories: string[];
}

export interface SshConfigHost {
  alias: string;
  hostName: string | null;
  user: string | null;
  port: number | null;
  identityFile: string | null;
}

export interface TestSshAgentRequest {
  provider: AgentProvider;
  customCommand?: string;
  ssh: SshTargetConfig;
}

export interface SshTestResult {
  ok: boolean;
  latencyMs: number;
  remoteInfo: string;
  remoteCliPath: string | null;
  remoteCwdExists: boolean;
  remoteHasGit: boolean;
  message: string;
}

export interface AgentProfile {
  id: string;
  name: string;
  role: string;
  provider: AgentProvider;
  avatarColor: string;
  instructions: string;
  model: string;
  customCommand: string;
  extraArgs: string;
  autoMoveToReview: boolean;
  ssh?: SshTargetConfig | null;
  codexCloud?: CodexCloudConfig | null;
  createdAtMs: number;
}

export interface ImageAttachment {
  id: string;
  fileName: string;
  name?: string;
  mimeType: string;
  path: string;
  sizeBytes: number;
  createdAtMs: number;
}

export interface SaveImageAttachmentRequest {
  fileName: string;
  mimeType: string;
  dataBase64: string;
}

export interface IssueComment {
  id: string;
  authorType: "human" | "agent" | "system";
  authorId: string;
  authorName: string;
  body: string;
  attachments?: ImageAttachment[];
  runId: string | null;
  createdAtMs: number;
}

export interface IssueActivity {
  id: string;
  kind:
    | "created"
    | "status_changed"
    | "assigned"
    | "handoff"
    | "run_started"
    | "run_finished";
  actorName: string;
  summary: string;
  fromStatus: IssueStatus | null;
  toStatus: IssueStatus | null;
  handoffAgentId: string | null;
  createdAtMs: number;
}

export interface Issue {
  id: string;
  identifier: string;
  workspaceId?: string | null;
  title: string;
  description: string;
  status: IssueStatus;
  priority: IssuePriority;
  assigneeType: "human" | "agent" | null;
  assigneeId: string | null;
  labels: string[];
  position: number;
  supervisorAgentId?: string | null;
  attachments?: ImageAttachment[];
  comments: IssueComment[];
  activities: IssueActivity[];
  archived?: boolean;
  archivedAtMs?: number | null;
  createdAtMs: number;
  updatedAtMs: number;
}

export type AgentRunStatus =
  | "running"
  | "waiting_quota"
  | "succeeded"
  | "failed"
  | "cancelled";

export interface QuotaWaitInfo {
  resumeAtMs: number;
  detectedAtMs: number;
  attempt: number;
  maxAttempts: number;
  reason: string;
  parsedResetTime: boolean;
}

export interface AgentSessionRecord {
  issueId: string;
  agentId: string;
  provider: AgentProvider;
  sessionId: string;
  hostKey: string;
  turns: number;
  updatedAtMs: number;
}

export interface RemoteDetachedRun {
  ssh: SshTargetConfig;
  remoteDir: string;
  streamProtocol: string;
  stdoutByteOffset?: number;
  stderrByteOffset?: number;
}

export interface AgentRun {
  runId: string;
  workspaceId?: string | null;
  issueId: string;
  issueIdentifier: string;
  agentId: string;
  agentName: string;
  provider: AgentProvider;
  trigger: string;
  status: AgentRunStatus;
  startedAtMs: number;
  endedAtMs: number | null;
  exitCode: number | null;
  changedFiles: string[];
  summary: string | null;
  sessionId?: string | null;
  resumedSession?: boolean;
  remoteDetached?: RemoteDetachedRun | null;
  phase?: "worker" | "supervisor" | null;
  round?: number | null;
  transport?: "acp" | "codex_app_server" | "codex_cloud" | "cli" | null;
  quotaWait?: QuotaWaitInfo | null;
  logs: LogLine[];
}

export interface WorkspaceDiffInfo {
  available: boolean;
  branch: string;
  changedFiles: string[];
  diffStat: string;
}

export interface WorkspaceFileDiff {
  path: string;
  available: boolean;
  isUntracked: boolean;
  isBinary: boolean;
  truncated: boolean;
  diff: string;
}

export type RuntimeUpdateState =
  | "idle"
  | "checking"
  | "up_to_date"
  | "update_available"
  | "updating"
  | "updated"
  | "failed";

export interface RuntimeUpdateInfo {
  provider: AgentProvider;
  currentVersion: string | null;
  latestVersion: string | null;
  state: RuntimeUpdateState;
  message: string | null;
  packageName: string | null;
  checkedAtMs: number | null;
}

export interface CheckRuntimesRequest {
  autoUpdate?: boolean;
  providers?: AgentProvider[];
  forceUpdate?: boolean;
}

export interface UpdateRemoteRuntimeRequest {
  provider: AgentProvider;
  customCommand?: string;
  ssh: SshTargetConfig;
}

export interface RemoteUpdateResult {
  ok: boolean;
  beforeVersion: string | null;
  afterVersion: string | null;
  message: string;
}

export interface AdeSnapshot {
  issues: Issue[];
  agents: AgentProfile[];
  runtimes: RuntimeInfo[];
  runs: AgentRun[];
  handoffs: Partial<Record<IssueStatus, string>>;
  autoUpdateRuntimes: boolean;
  autoResumeOnQuota: boolean;
  runtimeUpdates: RuntimeUpdateInfo[];
  sessions: AgentSessionRecord[];
}

export type AdeStreamEvent =
  | { type: "snapshotUpdated"; snapshot: AdeSnapshot }
  | { type: "runStarted"; run: AgentRun }
  | { type: "runLogAppended"; runId: string; line: LogLine }
  | { type: "runQuotaWaiting"; runId: string; quotaWait: QuotaWaitInfo }
  | { type: "runResumed"; runId: string }
  | {
      type: "runFinished";
      runId: string;
      status: AgentRunStatus;
      exitCode: number | null;
      endedAtMs: number;
      changedFiles: string[];
      summary: string | null;
    }
  | {
      type: "runtimeUpdatesChanged";
      runtimeUpdates: RuntimeUpdateInfo[];
      autoUpdateRuntimes: boolean;
    };

export interface CreateIssueRequest {
  title: string;
  workspaceId?: string | null;
  description?: string;
  status?: IssueStatus;
  priority?: IssuePriority;
  assigneeType?: "human" | "agent" | null;
  assigneeId?: string | null;
  labels?: string[];
  supervisorAgentId?: string | null;
  attachments?: ImageAttachment[];
  autoDispatch?: boolean;
}

export interface UpdateIssueRequest {
  id: string;
  workspaceId?: string | null;
  title?: string;
  description?: string;
  status?: IssueStatus;
  priority?: IssuePriority;
  updateAssignee?: boolean;
  assigneeType?: "human" | "agent" | null;
  assigneeId?: string | null;
  labels?: string[];
  position?: number;
  updateSupervisor?: boolean;
  supervisorAgentId?: string | null;
  attachments?: ImageAttachment[];
  archived?: boolean;
  autoDispatch?: boolean;
}

export interface AddCommentRequest {
  issueId: string;
  body: string;
  authorName?: string;
  triggerAgent?: boolean;
  targetAgentId?: string | null;
  freshSession?: boolean;
  attachments?: ImageAttachment[];
}

export interface SaveAgentRequest {
  id?: string | null;
  name: string;
  role: string;
  provider: AgentProvider;
  avatarColor: string;
  instructions: string;
  model?: string;
  customCommand?: string;
  extraArgs?: string;
  autoMoveToReview?: boolean;
  ssh?: SshTargetConfig | null;
  codexCloud?: CodexCloudConfig | null;
}

export interface DispatchAgentRequest {
  issueId: string;
  agentId?: string | null;
  promptNote?: string | null;
  trigger?: string | null;
  freshSession?: boolean;
}

export interface ModelOption {
  id: string;
  name: string;
  description: string | null;
  isDefault: boolean;
  supportedReasoningEfforts?: string[];
  defaultReasoningEffort?: string | null;
}

export interface ProviderModelsResponse {
  provider: AgentProvider;
  models: ModelOption[];
  currentModelId: string | null;
  source: "acp" | "codex_app_server" | "cli" | "catalog_json" | "preset" | "none";
  acpSupported: boolean;
  note: string | null;
}

export interface ListProviderModelsRequest {
  provider: AgentProvider;
  customCommand?: string;
  ssh?: SshTargetConfig | null;
  forceRefresh?: boolean;
}
