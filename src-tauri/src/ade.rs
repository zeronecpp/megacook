use crate::acp::{
    resolve_acp_launch_spec, AcpPermissionPolicy, AcpSessionClient, AcpTurnResult, AcpTurnStopKind,
    StructuredQuotaHint,
};
use crate::codex_app_server::{
    probe_codex_app_server_models, resolve_codex_app_server_spec, supervisor_verdict_output_schema,
    CodexAppServerClient,
};
use crate::models::{LogLine, WorkspaceSnapshot, WorkspaceTarget};
use crate::project_config::{ProjectConfig, RuntimeOverridesConfig};
use crate::workspace::{decode_lossy, silent_command};
use serde::{Deserialize, Serialize};
use std::collections::hash_map::DefaultHasher;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::fs;
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const MAX_LOGS_PER_AGENT_RUN: usize = 3000;
static ATTACHMENT_SEQ: AtomicU64 = AtomicU64::new(1);
const MAX_STORED_RUNS: usize = 60;

// Built-in supervision budgets & circuit-breaker limits (pulled downwards into control plane)
const MAX_SUPERVISED_REVIEW_ITERATIONS: u32 = 2;
const MAX_EVIDENCE_DIFF_CHARS: usize = 24_000;
const MAX_EVIDENCE_WORKER_SUMMARY_CHARS: usize = 2_400;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssueStatus {
    Backlog,
    Todo,
    InProgress,
    InReview,
    Blocked,
    Done,
    Cancelled,
}

impl IssueStatus {
    pub fn label(&self) -> &'static str {
        match self {
            IssueStatus::Backlog => "Backlog",
            IssueStatus::Todo => "Todo",
            IssueStatus::InProgress => "In Progress",
            IssueStatus::InReview => "In Review",
            IssueStatus::Blocked => "Blocked",
            IssueStatus::Done => "Done",
            IssueStatus::Cancelled => "Cancelled",
        }
    }

    pub fn is_dispatchable(&self) -> bool {
        matches!(
            self,
            IssueStatus::Todo | IssueStatus::InProgress | IssueStatus::InReview
        )
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IssuePriority {
    Urgent,
    High,
    Medium,
    Low,
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentProvider {
    Cursor,
    Codex,
    Antigravity,
    Gemini,
    Codebuddy,
    Claude,
    Opencode,
    Custom,
}

impl AgentProvider {
    pub fn key(&self) -> &'static str {
        match self {
            AgentProvider::Cursor => "cursor",
            AgentProvider::Codex => "codex",
            AgentProvider::Antigravity => "antigravity",
            AgentProvider::Gemini => "gemini",
            AgentProvider::Codebuddy => "codebuddy",
            AgentProvider::Claude => "claude",
            AgentProvider::Opencode => "opencode",
            AgentProvider::Custom => "custom",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeInfo {
    pub provider: AgentProvider,
    pub display_name: String,
    pub command_name: String,
    pub available: bool,
    pub resolved_path: Option<String>,
    pub version_hint: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelOption {
    pub id: String,
    pub name: String,
    pub description: Option<String>,
    pub is_default: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub supported_reasoning_efforts: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_reasoning_effort: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderModelsResponse {
    pub provider: AgentProvider,
    pub models: Vec<ModelOption>,
    pub current_model_id: Option<String>,
    pub source: String, // "acp" | "cli" | "catalog_json" | "preset" | "none"
    pub acp_supported: bool,
    pub note: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTargetConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub host: String,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub port: Option<u16>,
    #[serde(default)]
    pub identity_file: String,
    #[serde(default)]
    pub remote_cwd: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SshConfigHost {
    pub alias: String,
    pub host_name: Option<String>,
    pub user: Option<String>,
    pub port: Option<u16>,
    pub identity_file: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TestSshAgentRequest {
    pub provider: AgentProvider,
    #[serde(default)]
    pub custom_command: String,
    pub ssh: SshTargetConfig,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SshTestResult {
    pub ok: bool,
    pub latency_ms: u64,
    pub remote_info: String,
    pub remote_cli_path: Option<String>,
    pub remote_cwd_exists: bool,
    pub remote_has_git: bool,
    pub message: String,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ListProviderModelsRequest {
    pub provider: AgentProvider,
    #[serde(default)]
    pub custom_command: String,
    #[serde(default)]
    pub ssh: Option<SshTargetConfig>,
    #[serde(default)]
    pub force_refresh: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodexCloudConfig {
    #[serde(default)]
    pub enabled: bool,
    /// Optional Codex Cloud environment ID (`--env <ENV_ID>`).
    /// Leave empty to use Default Cloud environment; set explicitly when managing multiple Cloud hosts.
    #[serde(default)]
    pub env_id: String,
    /// Optional human-readable label (e.g. "主项目云环境", "测试环境 B").
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentProfile {
    pub id: String,
    pub name: String,
    pub role: String,
    pub provider: AgentProvider,
    pub avatar_color: String,
    pub instructions: String,
    pub model: String,
    pub custom_command: String,
    pub extra_args: String,
    #[serde(default = "default_true")]
    pub auto_move_to_review: bool,
    #[serde(default)]
    pub ssh: Option<SshTargetConfig>,
    #[serde(default)]
    pub codex_cloud: Option<CodexCloudConfig>,
    pub created_at_ms: u64,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImageAttachment {
    pub id: String,
    #[serde(default, alias = "name")]
    pub file_name: String,
    pub mime_type: String,
    pub path: String,
    #[serde(default)]
    pub size_bytes: u64,
    #[serde(default)]
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveImageAttachmentRequest {
    #[serde(default, alias = "name")]
    pub file_name: String,
    pub mime_type: String,
    pub data_base64: String,
}

#[derive(Debug, Clone)]
pub(crate) struct SteerPayload {
    pub message: String,
    pub image_paths: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueComment {
    pub id: String,
    pub author_type: String, // "human" | "agent" | "system"
    pub author_id: String,
    pub author_name: String,
    pub body: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ImageAttachment>,
    pub run_id: Option<String>,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IssueActivity {
    pub id: String,
    pub kind: String, // "created" | "status_changed" | "assigned" | "handoff" | "run_started" | "run_finished"
    pub actor_name: String,
    pub summary: String,
    pub from_status: Option<IssueStatus>,
    pub to_status: Option<IssueStatus>,
    pub handoff_agent_id: Option<String>,
    pub created_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Issue {
    pub id: String,
    pub identifier: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub title: String,
    pub description: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub attachments: Vec<ImageAttachment>,
    pub status: IssueStatus,
    pub priority: IssuePriority,
    pub assignee_type: Option<String>, // "human" | "agent"
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    pub position: f64,
    #[serde(default)]
    pub supervisor_agent_id: Option<String>,
    #[serde(default)]
    pub comments: Vec<IssueComment>,
    #[serde(default)]
    pub activities: Vec<IssueActivity>,
    #[serde(default)]
    pub archived: bool,
    #[serde(default)]
    pub archived_at_ms: Option<u64>,
    pub created_at_ms: u64,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AgentRunStatus {
    Running,
    WaitingQuota,
    Succeeded,
    Failed,
    Cancelled,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct QuotaWaitInfo {
    pub resume_at_ms: u64,
    pub detected_at_ms: u64,
    pub attempt: u32,
    pub max_attempts: u32,
    pub reason: String,
    #[serde(default)]
    pub parsed_reset_time: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentSessionRecord {
    pub issue_id: String,
    pub agent_id: String,
    pub provider: AgentProvider,
    pub session_id: String,
    pub host_key: String,
    pub turns: u32,
    pub updated_at_ms: u64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteDetachedRun {
    pub ssh: SshTargetConfig,
    pub remote_dir: String,
    pub stream_protocol: String,
    #[serde(default)]
    pub stdout_byte_offset: u64,
    #[serde(default)]
    pub stderr_byte_offset: u64,
    #[serde(default)]
    pub before_snapshot_raw: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentRun {
    pub run_id: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub issue_id: String,
    pub issue_identifier: String,
    pub agent_id: String,
    pub agent_name: String,
    pub provider: AgentProvider,
    pub trigger: String, // "assign" | "move" | "mention" | "comment" | "manual" | "handoff"
    pub status: AgentRunStatus,
    pub started_at_ms: u64,
    pub ended_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub changed_files: Vec<String>,
    pub summary: Option<String>,
    #[serde(default)]
    pub session_id: Option<String>,
    #[serde(default)]
    pub resumed_session: bool,
    #[serde(default)]
    pub remote_detached: Option<RemoteDetachedRun>,
    #[serde(default)]
    pub phase: Option<String>, // "worker" | "supervisor"
    #[serde(default)]
    pub round: Option<u32>,
    #[serde(default)]
    pub transport: Option<String>, // "acp" | "cli"
    #[serde(default)]
    pub quota_wait: Option<QuotaWaitInfo>,
    #[serde(default)]
    pub logs: Vec<LogLine>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceDiffInfo {
    pub available: bool,
    pub branch: String,
    pub changed_files: Vec<String>,
    pub diff_stat: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceFileDiff {
    pub path: String,
    pub available: bool,
    pub is_untracked: bool,
    pub is_binary: bool,
    pub truncated: bool,
    pub diff: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RuntimeUpdateState {
    Idle,
    Checking,
    UpToDate,
    UpdateAvailable,
    Updating,
    Updated,
    Failed,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeUpdateInfo {
    pub provider: AgentProvider,
    pub current_version: Option<String>,
    pub latest_version: Option<String>,
    pub state: RuntimeUpdateState,
    pub message: Option<String>,
    pub package_name: Option<String>,
    pub checked_at_ms: Option<u64>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckRuntimesRequest {
    #[serde(default)]
    pub auto_update: bool,
    #[serde(default)]
    pub providers: Vec<AgentProvider>,
    #[serde(default)]
    pub force_update: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateRemoteRuntimeRequest {
    pub provider: AgentProvider,
    #[serde(default)]
    pub custom_command: String,
    pub ssh: SshTargetConfig,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RemoteUpdateResult {
    pub ok: bool,
    pub before_version: Option<String>,
    pub after_version: Option<String>,
    pub message: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AdeSnapshot {
    pub issues: Vec<Issue>,
    pub agents: Vec<AgentProfile>,
    pub runtimes: Vec<RuntimeInfo>,
    pub runs: Vec<AgentRun>,
    pub handoffs: HashMap<IssueStatus, String>,
    pub auto_update_runtimes: bool,
    #[serde(default = "default_true")]
    pub auto_resume_on_quota: bool,
    pub runtime_updates: Vec<RuntimeUpdateInfo>,
    #[serde(default)]
    pub sessions: Vec<AgentSessionRecord>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum AdeStreamEvent {
    #[serde(rename_all = "camelCase")]
    SnapshotUpdated { snapshot: AdeSnapshot },
    #[serde(rename_all = "camelCase")]
    RunStarted { run: AgentRun },
    #[serde(rename_all = "camelCase")]
    RunLogAppended { run_id: String, line: LogLine },
    #[serde(rename_all = "camelCase")]
    RunQuotaWaiting {
        run_id: String,
        quota_wait: QuotaWaitInfo,
    },
    #[serde(rename_all = "camelCase")]
    RunResumed { run_id: String },
    #[serde(rename_all = "camelCase")]
    RunFinished {
        run_id: String,
        status: AgentRunStatus,
        exit_code: Option<i32>,
        ended_at_ms: u64,
        changed_files: Vec<String>,
        summary: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    RuntimeUpdatesChanged {
        runtime_updates: Vec<RuntimeUpdateInfo>,
        auto_update_runtimes: bool,
    },
}

// ---------- Request Payloads ----------

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CreateIssueRequest {
    pub title: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub attachments: Vec<ImageAttachment>,
    pub status: Option<IssueStatus>,
    pub priority: Option<IssuePriority>,
    pub assignee_type: Option<String>,
    pub assignee_id: Option<String>,
    #[serde(default)]
    pub labels: Vec<String>,
    #[serde(default)]
    pub supervisor_agent_id: Option<String>,
    #[serde(default)]
    pub auto_dispatch: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateIssueRequest {
    pub id: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    pub title: Option<String>,
    pub description: Option<String>,
    #[serde(default)]
    pub attachments: Option<Vec<ImageAttachment>>,
    pub status: Option<IssueStatus>,
    pub priority: Option<IssuePriority>,
    /// When `update_assignee` is true, `assignee_type` / `assignee_id` replace existing values (allowing clearing to None).
    #[serde(default)]
    pub update_assignee: bool,
    pub assignee_type: Option<String>,
    pub assignee_id: Option<String>,
    pub labels: Option<Vec<String>>,
    pub position: Option<f64>,
    #[serde(default)]
    pub update_supervisor: bool,
    #[serde(default)]
    pub supervisor_agent_id: Option<String>,
    pub archived: Option<bool>,
    #[serde(default)]
    pub auto_dispatch: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AddCommentRequest {
    pub issue_id: String,
    #[serde(default)]
    pub body: String,
    #[serde(default)]
    pub attachments: Vec<ImageAttachment>,
    pub author_name: Option<String>,
    #[serde(default)]
    pub trigger_agent: Option<bool>,
    #[serde(default)]
    pub target_agent_id: Option<String>,
    #[serde(default)]
    pub fresh_session: bool,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveAgentRequest {
    pub id: Option<String>,
    pub name: String,
    pub role: String,
    pub provider: AgentProvider,
    pub avatar_color: String,
    pub instructions: String,
    #[serde(default)]
    pub model: String,
    #[serde(default)]
    pub custom_command: String,
    #[serde(default)]
    pub extra_args: String,
    #[serde(default = "default_true")]
    pub auto_move_to_review: bool,
    #[serde(default)]
    pub ssh: Option<SshTargetConfig>,
    #[serde(default)]
    pub codex_cloud: Option<CodexCloudConfig>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DispatchAgentRequest {
    pub issue_id: String,
    pub agent_id: Option<String>,
    pub prompt_note: Option<String>,
    pub trigger: Option<String>,
    #[serde(default)]
    pub fresh_session: bool,
}

// ---------- Persisted State ----------

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PersistedAdeState {
    next_issue_seq: u64,
    next_run_seq: u64,
    issues: Vec<Issue>,
    agents: Vec<AgentProfile>,
    runs: Vec<AgentRun>,
    handoffs: HashMap<IssueStatus, String>,
    #[serde(default = "default_true")]
    auto_update_runtimes: bool,
    #[serde(default = "default_true")]
    auto_resume_on_quota: bool,
    #[serde(default)]
    sessions: HashMap<String, AgentSessionRecord>,
}

struct ActiveAgentRunControl {
    cancel_flag: Arc<AtomicBool>,
    wake_now_flag: Arc<AtomicBool>,
    pid: Arc<Mutex<Option<u32>>>,
    remote_kill_target: Arc<Mutex<Option<(SshTargetConfig, String)>>>,
    steer_tx: Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>>,
    is_acp: Arc<AtomicBool>,
    issue_id: String,
    provider: AgentProvider,
}

#[derive(Clone)]
pub struct AdeManager {
    state_path: Arc<PathBuf>,
    state: Arc<Mutex<PersistedAdeState>>,
    project_config: Arc<Mutex<ProjectConfig>>,
    active_runs: Arc<Mutex<HashMap<String, ActiveAgentRunControl>>>,
    model_cache: Arc<Mutex<HashMap<String, ProviderModelsResponse>>>,
    runtime_updates: Arc<Mutex<HashMap<AgentProvider, RuntimeUpdateInfo>>>,
    updating_providers: Arc<Mutex<HashSet<AgentProvider>>>,
}

impl AdeManager {
    pub fn new(config_dir: PathBuf, initial_project_config: ProjectConfig) -> Self {
        let state_path = config_dir.join("ade_state.json");
        let mut loaded = load_persisted(&state_path)
            .unwrap_or_else(|| seed_initial_state(&initial_project_config));

        // Local runs (or legacy foreground SSH runs) cannot survive an app exit and are marked cancelled.
        // Detached SSH runs (`remote_detached.is_some()`) stay Running so startup recovery can
        // re-attach to the remote host and pull their final result & logs.
        // `WaitingQuota` runs stay WaitingQuota so `recover_quota_waiting_runs` resumes their countdown on startup.
        let now = now_ms();
        let mut dirty = false;
        for run in &mut loaded.runs {
            if run.status == AgentRunStatus::Running && run.remote_detached.is_none() {
                run.status = AgentRunStatus::Cancelled;
                run.ended_at_ms = Some(now);
                dirty = true;
            }
        }
        // Strip untouched legacy built-in default instructions so CLI agents rely on their own
        // system prompts & project rules (CLAUDE.md / AGENTS.md / .cursor/rules).
        for agent in &mut loaded.agents {
            if is_legacy_default_instructions(&agent.instructions, &initial_project_config) {
                agent.instructions.clear();
                dirty = true;
            }
        }
        if dirty {
            let _ = save_persisted(&state_path, &loaded);
        }

        Self {
            state_path: Arc::new(state_path),
            state: Arc::new(Mutex::new(loaded)),
            project_config: Arc::new(Mutex::new(initial_project_config)),
            active_runs: Arc::new(Mutex::new(HashMap::new())),
            model_cache: Arc::new(Mutex::new(HashMap::new())),
            runtime_updates: Arc::new(Mutex::new(HashMap::new())),
            updating_providers: Arc::new(Mutex::new(HashSet::new())),
        }
    }

    pub fn set_project_config(&self, next: ProjectConfig) {
        if let Ok(mut guard) = self.project_config.lock() {
            *guard = next;
        }
    }

    pub fn project_config(&self) -> ProjectConfig {
        self.project_config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn issue_workspace_id(&self, issue_id: &str) -> Option<String> {
        let st = self.state.lock().ok()?;
        st.issues
            .iter()
            .find(|i| i.id == issue_id)
            .and_then(|i| i.workspace_id.clone())
    }

    /// One-time automatic migration from single-path + per-agent SSH/Cloud config
    /// to multi-workspace registry + pure global Agent roles.
    pub fn migrate_legacy_workspaces(&self, workspace_mgr: &crate::workspace::WorkspaceManager) {
        let default_local_id = workspace_mgr.default_local_workspace_id();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut dirty = false;
        let mut legacy_agent_ws: HashMap<String, String> = HashMap::new();

        for agent in &mut st.agents {
            if let Some(cloud) = active_codex_cloud(agent).cloned() {
                if let Some(ws_id) = workspace_mgr.ensure_cloud_workspace(
                    &agent.name,
                    &cloud.env_id,
                    &cloud.label,
                ) {
                    legacy_agent_ws.insert(agent.id.clone(), ws_id);
                }
                agent.codex_cloud = None;
                dirty = true;
            } else if let Some(ssh) = active_ssh(agent.ssh.as_ref()).cloned() {
                if let Some(ws_id) = workspace_mgr.ensure_ssh_workspace(
                    &agent.name,
                    &ssh.host,
                    &ssh.user,
                    ssh.port,
                    &ssh.identity_file,
                    &ssh.remote_cwd,
                ) {
                    legacy_agent_ws.insert(agent.id.clone(), ws_id);
                }
                agent.ssh = None;
                dirty = true;
            } else if agent.ssh.is_some() || agent.codex_cloud.is_some() {
                agent.ssh = None;
                agent.codex_cloud = None;
                dirty = true;
            }
        }

        // Backfill Issue.workspace_id
        let runs_snapshot = st.runs.clone();
        for issue in &mut st.issues {
            if issue
                .workspace_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            {
                let inferred = issue
                    .assignee_id
                    .as_deref()
                    .and_then(|aid| legacy_agent_ws.get(aid).cloned())
                    .or_else(|| {
                        runs_snapshot
                            .iter()
                            .find(|r| r.issue_id == issue.id)
                            .and_then(|r| legacy_agent_ws.get(&r.agent_id).cloned())
                    })
                    .unwrap_or_else(|| default_local_id.clone());
                issue.workspace_id = Some(inferred);
                dirty = true;
            }
        }

        // Backfill AgentRun.workspace_id
        let issue_ws_map: HashMap<String, String> = st
            .issues
            .iter()
            .filter_map(|i| i.workspace_id.as_ref().map(|w| (i.id.clone(), w.clone())))
            .collect();
        for run in &mut st.runs {
            if run
                .workspace_id
                .as_deref()
                .is_none_or(|s| s.trim().is_empty())
            {
                let ws_id = issue_ws_map
                    .get(&run.issue_id)
                    .cloned()
                    .or_else(|| legacy_agent_ws.get(&run.agent_id).cloned())
                    .unwrap_or_else(|| default_local_id.clone());
                run.workspace_id = Some(ws_id);
                dirty = true;
            }
        }

        if dirty {
            let _ = save_persisted(&self.state_path, &st);
        }
    }

    /// Re-attaches to any detached SSH remote runs that were still Running before app restart / PC shutdown.
    pub fn recover_detached_remote_runs(&self, app: AppHandle) {
        let candidates: Vec<(AgentRun, AgentProfile, RemoteDetachedRun)> = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.runs
                .iter()
                .filter(|r| r.status == AgentRunStatus::Running)
                .filter_map(|r| {
                    let detached = r.remote_detached.clone()?;
                    let agent = st
                        .agents
                        .iter()
                        .find(|a| a.id == r.agent_id)
                        .cloned()
                        .unwrap_or_else(|| AgentProfile {
                            id: r.agent_id.clone(),
                            name: r.agent_name.clone(),
                            role: "Remote Agent".into(),
                            provider: r.provider.clone(),
                            avatar_color: "sky".into(),
                            instructions: String::new(),
                            model: String::new(),
                            custom_command: String::new(),
                            extra_args: String::new(),
                            auto_move_to_review: true,
                            ssh: Some(detached.ssh.clone()),
                            codex_cloud: None,
                            created_at_ms: 0,
                        });
                    Some((r.clone(), agent, detached))
                })
                .collect()
        };

        for (run, agent, detached) in candidates {
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let wake_now_flag = Arc::new(AtomicBool::new(false));
            let pid_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
            let remote_kill_slot: Arc<Mutex<Option<(SshTargetConfig, String)>>> =
                Arc::new(Mutex::new(Some((
                    detached.ssh.clone(),
                    detached.remote_dir.clone(),
                ))));
            {
                let mut active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
                if active.contains_key(&run.run_id) {
                    continue;
                }
                active.insert(
                    run.run_id.clone(),
                    ActiveAgentRunControl {
                        cancel_flag: cancel_flag.clone(),
                        wake_now_flag: wake_now_flag.clone(),
                        pid: pid_slot.clone(),
                        remote_kill_target: remote_kill_slot.clone(),
                        steer_tx: Arc::new(Mutex::new(None)),
                        is_acp: Arc::new(AtomicBool::new(false)),
                        issue_id: run.issue_id.clone(),
                        provider: run.provider.clone(),
                    },
                );
            }

            let manager = self.clone();
            let app_clone = app.clone();
            thread::spawn(move || {
                recover_single_detached_remote_run(
                    manager,
                    app_clone,
                    run,
                    agent,
                    detached,
                    cancel_flag,
                    pid_slot,
                );
            });
        }
    }

    /// Resumes countdown & auto-resume for any `WaitingQuota` runs persisted before app restart.
    pub fn recover_quota_waiting_runs(&self, app: AppHandle, workspace: crate::workspace::WorkspaceManager) {
        let candidates: Vec<(AgentRun, Issue, AgentProfile, QuotaWaitInfo)> = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut out = Vec::new();
            let mut cancelled_orphans = false;
            let now = now_ms();
            let issues = st.issues.clone();
            let agents = st.agents.clone();

            for r in st.runs.iter_mut() {
                if r.status != AgentRunStatus::WaitingQuota {
                    continue;
                }
                let Some(qw) = r.quota_wait.clone() else {
                    r.status = AgentRunStatus::Cancelled;
                    r.ended_at_ms = Some(now);
                    cancelled_orphans = true;
                    continue;
                };
                let issue_opt = issues.iter().find(|i| i.id == r.issue_id).cloned();
                let agent_opt = agents.iter().find(|a| a.id == r.agent_id).cloned();
                match (issue_opt, agent_opt) {
                    (Some(issue), Some(agent)) => out.push((r.clone(), issue, agent, qw)),
                    _ => {
                        r.status = AgentRunStatus::Cancelled;
                        r.quota_wait = None;
                        r.ended_at_ms = Some(now);
                        cancelled_orphans = true;
                    }
                }
            }
            if cancelled_orphans {
                let _ = save_persisted(&self.state_path, &st);
            }
            out
        };

        for (run, issue, agent, qw) in candidates {
            let cancel_flag = Arc::new(AtomicBool::new(false));
            let wake_now_flag = Arc::new(AtomicBool::new(false));
            let pid_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
            let remote_kill_slot: Arc<Mutex<Option<(SshTargetConfig, String)>>> =
                Arc::new(Mutex::new(None));
            let steer_tx_slot: Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>> =
                Arc::new(Mutex::new(None));
            let is_acp_flag = Arc::new(AtomicBool::new(false));

            {
                let mut active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
                if active.contains_key(&run.run_id) {
                    continue;
                }
                active.insert(
                    run.run_id.clone(),
                    ActiveAgentRunControl {
                        cancel_flag: cancel_flag.clone(),
                        wake_now_flag: wake_now_flag.clone(),
                        pid: pid_slot.clone(),
                        remote_kill_target: remote_kill_slot.clone(),
                        steer_tx: steer_tx_slot.clone(),
                        is_acp: is_acp_flag.clone(),
                        issue_id: issue.id.clone(),
                        provider: agent.provider.clone(),
                    },
                );
            }

            let manager = self.clone();
            let app_clone = app.clone();
            let ws_mgr = workspace.clone();
            thread::spawn(move || {
                let mut seq: u64 = run
                    .logs
                    .iter()
                    .map(|l| l.seq)
                    .max()
                    .unwrap_or(0)
                    .saturating_add(1);
                push_agent_log(
                    &manager,
                    &app_clone,
                    &run.run_id,
                    &mut seq,
                    "system",
                    "↻ 桌面端重启，已恢复额度冷却等待状态。".into(),
                );
                let outcome = wait_for_quota_reset(
                    &manager,
                    &app_clone,
                    &run.run_id,
                    &mut seq,
                    &qw,
                    &cancel_flag,
                    &wake_now_flag,
                );
                match outcome {
                    QuotaWaitOutcome::Cancelled => {
                        finalize_agent_run(
                            &manager,
                            &app_clone,
                            &issue.id,
                            &agent,
                            run.run_id,
                            &run.trigger,
                            run.resumed_session,
                            AgentRunStatus::Cancelled,
                            None,
                            Vec::new(),
                            Vec::new(),
                        );
                    }
                    QuotaWaitOutcome::ResumeNow => {
                        let ws_snap = ws_mgr.snapshot_light_for(issue.workspace_id.as_deref());
                        let effective_agent =
                            bind_agent_to_workspace(&agent, &ws_snap).unwrap_or(agent);
                        let runtimes = detect_local_runtimes(&ws_snap.project_config.runtimes);
                        let host_key = agent_host_key(&effective_agent);
                        let resume_sid =
                            lookup_saved_session(&manager, &issue.id, &effective_agent, &host_key);
                        let resume_prompt_override = if resume_sid.is_some() {
                            Some(QUOTA_RESUME_PROMPT.to_string())
                        } else {
                            None
                        };
                        execute_agent_run(
                            manager,
                            app_clone,
                            ws_snap,
                            runtimes,
                            issue,
                            effective_agent,
                            run.run_id,
                            run.trigger,
                            None,
                            resume_sid,
                            false,
                            qw.attempt,
                            seq,
                            resume_prompt_override,
                            cancel_flag,
                            wake_now_flag,
                            pid_slot,
                            remote_kill_slot,
                            steer_tx_slot,
                            is_acp_flag,
                        );
                    }
                }
            });
        }
    }

    pub fn list_provider_models(
        &self,
        workspace: &WorkspaceSnapshot,
        req: ListProviderModelsRequest,
    ) -> ProviderModelsResponse {
        let normalized_ssh = normalize_ssh_config(req.ssh);
        let ssh_key = active_ssh(normalized_ssh.as_ref())
            .map(ssh_cache_key)
            .unwrap_or_else(|| "local".to_string());
        let cache_key = format!(
            "{:?}::{}::{}",
            req.provider,
            req.custom_command.trim(),
            ssh_key
        );
        if !req.force_refresh {
            if let Ok(cache) = self.model_cache.lock() {
                if let Some(hit) = cache.get(&cache_key) {
                    return hit.clone();
                }
            }
        }

        let rt_cfg = self.project_config().runtimes;
        let res = if let Some(ssh) = active_ssh(normalized_ssh.as_ref()) {
            discover_remote_provider_models(ssh, &req.provider, req.custom_command.trim(), &rt_cfg)
        } else {
            discover_provider_models(workspace, &req.provider, req.custom_command.trim(), &rt_cfg)
        };
        if !res.models.is_empty() {
            if let Ok(mut cache) = self.model_cache.lock() {
                cache.insert(cache_key, res.clone());
            }
        }
        res
    }

    pub(crate) fn cloud_thread_for_run(&self, run_id: &str, exporting: bool) -> Result<String, String> {
        let state = self.state.lock().map_err(|_| "无法读取会话记录")?;
        let run = state.runs.iter().find(|r| r.run_id == run_id)
            .filter(|r| r.transport.as_deref() == Some("codex_cloud"))
            .ok_or("找不到这次 Codex Cloud 运行，请刷新看板")?;
        let id = run.session_id.clone().ok_or("该次运行尚未返回云会话 ID")?;
        if exporting && state.runs.iter().any(|r| r.session_id.as_ref() == Some(&id)
            && matches!(r.status, AgentRunStatus::Running | AgentRunStatus::WaitingQuota)) {
            return Err("云会话正在运行，请在该任务结束后再读取文件".into());
        }
        Ok(id)
    }

    pub fn snapshot(&self) -> AdeSnapshot {
        let runtimes = detect_local_runtimes(&self.project_config().runtimes);
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let runtime_updates = self.collect_runtime_updates(&runtimes);
        AdeSnapshot {
            issues: st.issues.clone(),
            agents: st.agents.clone(),
            runtimes,
            runs: st.runs.clone(),
            handoffs: st.handoffs.clone(),
            auto_update_runtimes: st.auto_update_runtimes,
            auto_resume_on_quota: st.auto_resume_on_quota,
            runtime_updates,
            sessions: st.sessions.values().cloned().collect(),
        }
    }

    pub fn set_auto_update_runtimes(&self, app: &AppHandle, enabled: bool) -> Result<bool, String> {
        {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            st.auto_update_runtimes = enabled;
            let _ = save_persisted(&self.state_path, &st);
        }
        self.emit_runtime_updates(app);
        self.emit_snapshot(app);
        Ok(enabled)
    }

    pub fn auto_resume_on_quota(&self) -> bool {
        self.state
            .lock()
            .map(|st| st.auto_resume_on_quota)
            .unwrap_or(true)
    }

    pub fn set_auto_resume_on_quota(&self, app: &AppHandle, enabled: bool) -> Result<bool, String> {
        {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            st.auto_resume_on_quota = enabled;
            let _ = save_persisted(&self.state_path, &st);
        }
        self.emit_snapshot(app);
        Ok(enabled)
    }

    pub fn resume_waiting_run_now(&self, run_id: &str) -> Result<(), String> {
        let active = self.active_runs.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
        let Some(ctrl) = active.get(run_id) else {
            return Err("该 Agent 任务未处于等待冷却状态".into());
        };
        ctrl.wake_now_flag.store(true, Ordering::SeqCst);
        Ok(())
    }

    pub fn check_and_update_runtimes(
        &self,
        app: &AppHandle,
        req: CheckRuntimesRequest,
    ) -> Vec<RuntimeUpdateInfo> {
        let runtimes = detect_local_runtimes(&self.project_config().runtimes);
        let targets: Vec<RuntimeInfo> = runtimes
            .iter()
            .filter(|rt| {
                rt.available
                    && (req.providers.is_empty() || req.providers.contains(&rt.provider))
            })
            .cloned()
            .collect();

        for rt in targets {
            let acquired = {
                let mut busy = self
                    .updating_providers
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                busy.insert(rt.provider.clone())
            };
            if !acquired {
                continue;
            }

            let manager = self.clone();
            let app_clone = app.clone();
            let auto_update = req.auto_update;
            let force_update = req.force_update;
            thread::spawn(move || {
                check_or_update_single_runtime(
                    &manager,
                    &app_clone,
                    &rt,
                    auto_update,
                    force_update,
                );
                if let Ok(mut busy) = manager.updating_providers.lock() {
                    busy.remove(&rt.provider);
                }
            });
        }

        self.collect_runtime_updates(&runtimes)
    }

    pub fn update_remote_runtime(&self, req: UpdateRemoteRuntimeRequest) -> RemoteUpdateResult {
        let rt_cfg = self.project_config().runtimes;
        let res = run_remote_runtime_update(&req, &rt_cfg);
        if res.ok {
            if let Ok(mut cache) = self.model_cache.lock() {
                cache.clear();
            }
        }
        res
    }

    fn collect_runtime_updates(&self, runtimes: &[RuntimeInfo]) -> Vec<RuntimeUpdateInfo> {
        let map = self
            .runtime_updates
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let rt_cfg = self.project_config().runtimes;
        runtimes
            .iter()
            .filter(|rt| rt.available)
            .map(|rt| {
                if let Some(existing) = map.get(&rt.provider) {
                    existing.clone()
                } else {
                    let install = rt
                        .resolved_path
                        .as_deref()
                        .map(|p| inspect_local_runtime_install(&rt.provider, p, &rt_cfg))
                        .unwrap_or_default();
                    RuntimeUpdateInfo {
                        provider: rt.provider.clone(),
                        current_version: install.current_version.or_else(|| rt.version_hint.clone()),
                        latest_version: None,
                        state: RuntimeUpdateState::Idle,
                        message: None,
                        package_name: install.npm_package,
                        checked_at_ms: None,
                    }
                }
            })
            .collect()
    }

    fn set_runtime_update_status(&self, app: &AppHandle, info: RuntimeUpdateInfo) {
        if let Ok(mut map) = self.runtime_updates.lock() {
            map.insert(info.provider.clone(), info);
        }
        self.emit_runtime_updates(app);
    }

    fn emit_runtime_updates(&self, app: &AppHandle) {
        let runtimes = detect_local_runtimes(&self.project_config().runtimes);
        let runtime_updates = self.collect_runtime_updates(&runtimes);
        let auto_update_runtimes = self
            .state
            .lock()
            .map(|st| st.auto_update_runtimes)
            .unwrap_or(true);
        let _ = app.emit(
            "ade-event",
            AdeStreamEvent::RuntimeUpdatesChanged {
                runtime_updates,
                auto_update_runtimes,
            },
        );
    }

    fn has_active_run_for_provider(&self, provider: &AgentProvider) -> bool {
        self.active_runs
            .lock()
            .map(|m| m.values().any(|c| &c.provider == provider))
            .unwrap_or(false)
    }

    fn clear_model_cache_for_provider(&self, provider: &AgentProvider) {
        let prefix = format!("{:?}::", provider);
        if let Ok(mut cache) = self.model_cache.lock() {
            cache.retain(|k, _| !k.starts_with(&prefix));
        }
    }

    pub fn create_issue(
        &self,
        app: &AppHandle,
        workspace: &WorkspaceSnapshot,
        req: CreateIssueRequest,
    ) -> Result<Issue, String> {
        let title = req.title.trim().to_string();
        if title.is_empty() {
            return Err("Issue 标题不能为空".into());
        }

        let now = now_ms();
        let status = req.status.unwrap_or(IssueStatus::Todo);
        let priority = req.priority.unwrap_or(IssuePriority::Medium);

        let (created, dispatch_agent_id) = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let seq = st.next_issue_seq;
            st.next_issue_seq += 1;

            let max_pos = st
                .issues
                .iter()
                .filter(|i| i.status == status)
                .map(|i| i.position)
                .fold(0.0_f64, f64::max);

            let mut assignee_type = req.assignee_type.clone();
            let mut assignee_id = req.assignee_id.clone();

            // Apply column handoff if no explicit assignee was specified (only if compatible with workspace)
            if assignee_id.is_none() {
                if let Some(handoff_agent) = st.handoffs.get(&status).cloned() {
                    if st
                        .agents
                        .iter()
                        .find(|a| a.id == handoff_agent)
                        .is_some_and(|a| is_agent_compatible_with_workspace(a, workspace))
                    {
                        assignee_type = Some("agent".into());
                        assignee_id = Some(handoff_agent);
                    }
                }
            }

            let issue_prefix = if !workspace.project_config.issue_prefix.trim().is_empty() {
                workspace.project_config.issue_prefix.clone()
            } else {
                self.project_config().issue_prefix
            };
            let identifier = format!("{}-{}", issue_prefix, seq);
            let id = format!("issue-{}-{}", seq, now);
            let resolved_workspace_id = req
                .workspace_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| workspace.workspace_id.clone());

            let mut activities = vec![IssueActivity {
                id: format!("act-{}-1", now),
                kind: "created".into(),
                actor_name: "Developer".into(),
                summary: format!("创建了 {}", identifier),
                from_status: None,
                to_status: Some(status.clone()),
                handoff_agent_id: None,
                created_at_ms: now,
            }];

            if assignee_type.as_deref() == Some("agent") {
                if let Some(aid) = &assignee_id {
                    let aname = st
                        .agents
                        .iter()
                        .find(|a| &a.id == aid)
                        .map(|a| a.name.clone())
                        .unwrap_or_else(|| aid.clone());
                    activities.push(IssueActivity {
                        id: format!("act-{}-2", now),
                        kind: "assigned".into(),
                        actor_name: "Developer".into(),
                        summary: format!("指派给 Agent {}", aname),
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: Some(aid.clone()),
                        created_at_ms: now,
                    });
                }
            }

            let supervisor_agent_id = req
                .supervisor_agent_id
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && st.agents.iter().any(|a| a.id == *s));

            let issue = Issue {
                id,
                identifier,
                workspace_id: Some(resolved_workspace_id),
                title,
                description: req.description,
                attachments: req.attachments,
                status: status.clone(),
                priority,
                assignee_type: assignee_type.clone(),
                assignee_id: assignee_id.clone(),
                labels: req.labels,
                position: max_pos + 1000.0,
                supervisor_agent_id,
                comments: Vec::new(),
                activities,
                archived: false,
                archived_at_ms: None,
                created_at_ms: now,
                updated_at_ms: now,
            };

            st.issues.push(issue.clone());
            let _ = save_persisted(&self.state_path, &st);

            let should_dispatch = req.auto_dispatch
                && status.is_dispatchable()
                && assignee_type.as_deref() == Some("agent");
            (issue, if should_dispatch { assignee_id } else { None })
        };

        self.emit_snapshot(app);

        if let Some(agent_id) = dispatch_agent_id {
            let _ = self.dispatch_agent(
                app,
                workspace,
                DispatchAgentRequest {
                    issue_id: created.id.clone(),
                    agent_id: Some(agent_id),
                    prompt_note: None,
                    trigger: Some("assign".into()),
                    fresh_session: false,
                },
            );
        }

        Ok(created)
    }

    pub fn update_issue(
        &self,
        app: &AppHandle,
        workspace: &WorkspaceSnapshot,
        req: UpdateIssueRequest,
    ) -> Result<Issue, String> {
        let now = now_ms();
        let (updated, dispatch_plan): (Issue, Option<(String, String)>) = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let handoffs_clone = st.handoffs.clone();
            let agents_clone = st.agents.clone();

            let Some(issue) = st.issues.iter_mut().find(|i| i.id == req.id) else {
                return Err(format!("未找到 Issue: {}", req.id));
            };

            let old_status = issue.status.clone();
            let old_assignee_id = issue.assignee_id.clone();
            let mut workspace_changed = false;

            if let Some(next_ws_id) = req.workspace_id {
                let clean_ws = next_ws_id.trim().to_string();
                if !clean_ws.is_empty() && issue.workspace_id.as_deref() != Some(clean_ws.as_str()) {
                    issue.workspace_id = Some(clean_ws);
                    workspace_changed = true;
                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-ws-{}", now, issue.activities.len() + 1),
                        kind: "status_changed".into(),
                        actor_name: "Developer".into(),
                        summary: format!("归属项目切换为「{}」", workspace.workspace_name),
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: None,
                        created_at_ms: now,
                    });
                }
            }

            if let Some(title) = req.title {
                let t = title.trim().to_string();
                if !t.is_empty() {
                    issue.title = t;
                }
            }
            if let Some(desc) = req.description {
                issue.description = desc;
            }
            if let Some(prio) = req.priority {
                issue.priority = prio;
            }
            if let Some(labels) = req.labels {
                issue.labels = labels;
            }
            if let Some(attachments) = req.attachments {
                issue.attachments = attachments;
            }
            if let Some(pos) = req.position {
                issue.position = pos;
            }
            if req.update_supervisor {
                let next_sup = req
                    .supervisor_agent_id
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty() && agents_clone.iter().any(|a| a.id == *s));
                if next_sup != issue.supervisor_agent_id {
                    let sup_label = next_sup
                        .as_ref()
                        .and_then(|sid| agents_clone.iter().find(|a| &a.id == sid).map(|a| a.name.clone()));
                    issue.supervisor_agent_id = next_sup.clone();
                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue.activities.len() + 1),
                        kind: "assigned".into(),
                        actor_name: "Developer".into(),
                        summary: match sup_label {
                            Some(name) => format!("监控者设置为 Agent: {}", name),
                            None => "监控者切换为 人工（手动）".into(),
                        },
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: next_sup,
                        created_at_ms: now,
                    });
                }
            }
            if let Some(next_archived) = req.archived {
                if next_archived != issue.archived {
                    issue.archived = next_archived;
                    issue.archived_at_ms = if next_archived { Some(now) } else { None };
                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue.activities.len() + 1),
                        kind: "status_changed".into(),
                        actor_name: "Developer".into(),
                        summary: if next_archived {
                            "归档了该 Issue".into()
                        } else {
                            "从归档恢复了该 Issue".into()
                        },
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: None,
                        created_at_ms: now,
                    });
                }
            }

            let mut status_changed = false;
            let mut handoff_triggered_agent: Option<String> = None;
            if let Some(next_status) = req.status {
                if next_status != old_status {
                    status_changed = true;
                    issue.status = next_status.clone();

                    // Check workflow column handoff on status transition
                    if let Some(handoff_agent) = handoffs_clone.get(&next_status) {
                        if agents_clone.iter().any(|a| &a.id == handoff_agent) {
                            issue.assignee_type = Some("agent".into());
                            issue.assignee_id = Some(handoff_agent.clone());
                            handoff_triggered_agent = Some(handoff_agent.clone());
                        }
                    }

                    let handoff_name = handoff_triggered_agent.as_ref().and_then(|aid| {
                        agents_clone
                            .iter()
                            .find(|a| &a.id == aid)
                            .map(|a| a.name.clone())
                    });

                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue.activities.len() + 1),
                        kind: if handoff_triggered_agent.is_some() {
                            "handoff".into()
                        } else {
                            "status_changed".into()
                        },
                        actor_name: "Developer".into(),
                        summary: match handoff_name {
                            Some(name) => format!(
                                "状态从 {} → {}，自动交接给 {}",
                                old_status.label(),
                                next_status.label(),
                                name
                            ),
                            None => format!(
                                "状态从 {} 变更为 {}",
                                old_status.label(),
                                next_status.label()
                            ),
                        },
                        from_status: Some(old_status.clone()),
                        to_status: Some(next_status.clone()),
                        handoff_agent_id: handoff_triggered_agent.clone(),
                        created_at_ms: now,
                    });
                }
            }

            let mut assignee_changed = false;
            if req.update_assignee {
                if req.assignee_id != old_assignee_id {
                    assignee_changed = true;
                }
                issue.assignee_type = req.assignee_type;
                issue.assignee_id = req.assignee_id;

                if assignee_changed {
                    let label = match (&issue.assignee_type, &issue.assignee_id) {
                        (Some(t), Some(aid)) if t == "agent" => {
                            let name = agents_clone
                                .iter()
                                .find(|a| &a.id == aid)
                                .map(|a| a.name.clone())
                                .unwrap_or_else(|| aid.clone());
                            format!("指派给 Agent {}", name)
                        }
                        (Some(t), Some(_)) if t == "human" => "指派给 Developer".into(),
                        _ => "取消了负责人".into(),
                    };
                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue.activities.len() + 1),
                        kind: "assigned".into(),
                        actor_name: "Developer".into(),
                        summary: label,
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: if issue.assignee_type.as_deref() == Some("agent") {
                            issue.assignee_id.clone()
                        } else {
                            None
                        },
                        created_at_ms: now,
                    });
                }
            }

            issue.updated_at_ms = now;
            let cloned = issue.clone();
            if workspace_changed {
                let iid = cloned.id.clone();
                st.sessions.retain(|_, s| s.issue_id != iid);
            }

            // Decide automatic Agent dispatch:
            // Backlog is a parking lot; moving from Backlog -> Todo/InProgress or handoff triggers agent.
            let mut plan: Option<(String, String)> = None;
            if req.auto_dispatch && !cloned.archived && cloned.status.is_dispatchable() {
                if let Some(aid) = handoff_triggered_agent {
                    plan = Some((aid, "handoff".into()));
                } else if cloned.assignee_type.as_deref() == Some("agent") {
                    if let Some(aid) = cloned.assignee_id.clone() {
                        if status_changed
                            && (old_status == IssueStatus::Backlog
                                || cloned.status == IssueStatus::InProgress)
                        {
                            plan = Some((aid, "move".into()));
                        } else if assignee_changed {
                            plan = Some((aid, "assign".into()));
                        }
                    }
                }
            }

            let _ = save_persisted(&self.state_path, &st);
            (cloned, plan)
        };

        self.emit_snapshot(app);

        if let Some((agent_id, trigger)) = dispatch_plan {
            let _ = self.dispatch_agent(
                app,
                workspace,
                DispatchAgentRequest {
                    issue_id: updated.id.clone(),
                    agent_id: Some(agent_id),
                    prompt_note: None,
                    trigger: Some(trigger),
                    fresh_session: false,
                },
            );
        }

        Ok(updated)
    }

    pub fn archive_status_issues(
        &self,
        app: &AppHandle,
        status: IssueStatus,
    ) -> Result<usize, String> {
        let now = now_ms();
        let active_issue_ids: HashSet<String> = {
            let active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
            active.values().map(|c| c.issue_id.clone()).collect()
        };

        let count = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let mut archived_count = 0usize;
            for issue in &mut st.issues {
                if issue.status == status
                    && !issue.archived
                    && !active_issue_ids.contains(&issue.id)
                {
                    issue.archived = true;
                    issue.archived_at_ms = Some(now);
                    issue.updated_at_ms = now;
                    issue.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue.activities.len() + 1),
                        kind: "status_changed".into(),
                        actor_name: "Developer".into(),
                        summary: format!("批量归档 {} 列任务", status.label()),
                        from_status: None,
                        to_status: None,
                        handoff_agent_id: None,
                        created_at_ms: now,
                    });
                    archived_count += 1;
                }
            }
            if archived_count > 0 {
                let _ = save_persisted(&self.state_path, &st);
            }
            archived_count
        };

        if count > 0 {
            self.emit_snapshot(app);
        }
        Ok(count)
    }

    pub fn delete_issue(&self, app: &AppHandle, issue_id: &str) -> Result<(), String> {
        // Cancel any active run on this issue first
        let runs_to_cancel: Vec<String> = {
            let active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
            active
                .iter()
                .filter(|(_, ctrl)| ctrl.issue_id == issue_id)
                .map(|(rid, _)| rid.clone())
                .collect()
        };
        for rid in runs_to_cancel {
            let _ = self.cancel_run(&rid);
        }

        {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            st.issues.retain(|i| i.id != issue_id);
            st.sessions.retain(|_, s| s.issue_id != issue_id);
            let _ = save_persisted(&self.state_path, &st);
        }
        self.emit_snapshot(app);
        Ok(())
    }

    pub fn add_comment(
        &self,
        app: &AppHandle,
        workspace: &WorkspaceSnapshot,
        req: AddCommentRequest,
    ) -> Result<Issue, String> {
        let body = req.body.trim().to_string();
        if body.is_empty() && req.attachments.is_empty() {
            return Err("评论内容和图片不能同时为空".into());
        }
        let now = now_ms();
        let attachments = req.attachments;

        let (updated, dispatch_plan) = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let agents_snapshot = st.agents.clone();
            let Some(issue) = st.issues.iter_mut().find(|i| i.id == req.issue_id) else {
                return Err(format!("未找到 Issue: {}", req.issue_id));
            };

            issue.comments.push(IssueComment {
                id: format!("cmt-{}-{}", now, issue.comments.len() + 1),
                author_type: "human".into(),
                author_id: "developer".into(),
                author_name: req.author_name.unwrap_or_else(|| "Developer".into()),
                body: body.clone(),
                attachments: attachments.clone(),
                run_id: None,
                created_at_ms: now,
            });
            issue.updated_at_ms = now;
            let cloned = issue.clone();
            let effective_body = if body.is_empty() && !attachments.is_empty() {
                "请查看附带的图片并继续处理。".to_string()
            } else {
                body.clone()
            };
            let plan = resolve_comment_dispatch(
                &cloned,
                &agents_snapshot,
                &effective_body,
                req.trigger_agent,
                req.target_agent_id.as_deref(),
                req.fresh_session,
            );
            let _ = save_persisted(&self.state_path, &st);
            (cloned, plan)
        };

        self.emit_snapshot(app);

        // Comment routing: @mention -> target/assigned agent, while keeping Issue status unchanged
        if let Some(plan) = dispatch_plan {
            let _ = self.dispatch_agent(
                app,
                workspace,
                DispatchAgentRequest {
                    issue_id: updated.id.clone(),
                    agent_id: Some(plan.agent_id),
                    prompt_note: Some(plan.prompt_note),
                    trigger: Some(plan.trigger),
                    fresh_session: plan.fresh_session,
                },
            );
        }

        Ok(updated)
    }

    pub fn save_agent(&self, app: &AppHandle, req: SaveAgentRequest) -> Result<AgentProfile, String> {
        let name = req.name.trim().to_string();
        if name.is_empty() {
            return Err("Agent 名称不能为空".into());
        }
        let normalized_ssh = normalize_ssh_config(req.ssh);
        if let Some(cfg) = &normalized_ssh {
            if cfg.enabled && cfg.host.is_empty() {
                return Err("开启 SSH 远程运行后必须填写主机名或 ~/.ssh/config 别名".into());
            }
        }
        let normalized_cloud = if req.provider == AgentProvider::Codex
            && active_ssh(normalized_ssh.as_ref()).is_none()
        {
            normalize_codex_cloud_config(req.codex_cloud)
        } else {
            None
        };
        let now = now_ms();

        let saved = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            if let Some(existing_id) = req.id.filter(|s| !s.trim().is_empty()) {
                if let Some(agent) = st.agents.iter_mut().find(|a| a.id == existing_id) {
                    agent.name = name;
                    agent.role = req.role.trim().to_string();
                    agent.provider = req.provider;
                    agent.avatar_color = req.avatar_color;
                    agent.instructions = req.instructions;
                    agent.model = req.model.trim().to_string();
                    agent.custom_command = req.custom_command.trim().to_string();
                    agent.extra_args = req.extra_args.trim().to_string();
                    agent.auto_move_to_review = req.auto_move_to_review;
                    agent.ssh = normalized_ssh;
                    agent.codex_cloud = normalized_cloud;
                    let cloned = agent.clone();
                    let _ = save_persisted(&self.state_path, &st);
                    cloned
                } else {
                    return Err(format!("未找到 Agent: {}", existing_id));
                }
            } else {
                let profile = AgentProfile {
                    id: format!("agent-{}", now),
                    name,
                    role: req.role.trim().to_string(),
                    provider: req.provider,
                    avatar_color: req.avatar_color,
                    instructions: req.instructions,
                    model: req.model.trim().to_string(),
                    custom_command: req.custom_command.trim().to_string(),
                    extra_args: req.extra_args.trim().to_string(),
                    auto_move_to_review: req.auto_move_to_review,
                    ssh: normalized_ssh,
                    codex_cloud: normalized_cloud,
                    created_at_ms: now,
                };
                st.agents.push(profile.clone());
                let _ = save_persisted(&self.state_path, &st);
                profile
            }
        };

        self.emit_snapshot(app);
        Ok(saved)
    }

    pub fn delete_agent(&self, app: &AppHandle, agent_id: &str) -> Result<(), String> {
        {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            st.agents.retain(|a| a.id != agent_id);
            st.handoffs.retain(|_, v| v != agent_id);
            st.sessions.retain(|_, s| s.agent_id != agent_id);
            for issue in &mut st.issues {
                if issue.assignee_type.as_deref() == Some("agent")
                    && issue.assignee_id.as_deref() == Some(agent_id)
                {
                    issue.assignee_type = None;
                    issue.assignee_id = None;
                }
                if issue.supervisor_agent_id.as_deref() == Some(agent_id) {
                    issue.supervisor_agent_id = None;
                }
            }
            let _ = save_persisted(&self.state_path, &st);
        }
        self.emit_snapshot(app);
        Ok(())
    }

    pub fn set_handoffs(
        &self,
        app: &AppHandle,
        handoffs: HashMap<IssueStatus, String>,
    ) -> Result<HashMap<IssueStatus, String>, String> {
        let cleaned: HashMap<IssueStatus, String> = handoffs
            .into_iter()
            .filter(|(_, v)| !v.trim().is_empty())
            .collect();
        {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            st.handoffs = cleaned.clone();
            let _ = save_persisted(&self.state_path, &st);
        }
        self.emit_snapshot(app);
        Ok(cleaned)
    }

    pub fn dispatch_agent(
        &self,
        app: &AppHandle,
        workspace: &WorkspaceSnapshot,
        req: DispatchAgentRequest,
    ) -> Result<AgentRun, String> {
        let now = now_ms();
        let runtimes = detect_local_runtimes(&self.project_config().runtimes);

        // Check if this issue already has an active run
        {
            let active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
            if active.values().any(|c| c.issue_id == req.issue_id) {
                return Err("该 Issue 当前已有正在运行的 Agent 任务，请等待完成或先停止".into());
            }
        }

        let (issue_snapshot, agent_profile, supervisor_profile, run_summary, resume_session_id) = {
            let mut st = self.state.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let issue = st
                .issues
                .iter()
                .find(|i| i.id == req.issue_id)
                .cloned()
                .ok_or_else(|| format!("未找到 Issue: {}", req.issue_id))?;

            let target_agent_id = req
                .agent_id
                .or_else(|| {
                    if issue.assignee_type.as_deref() == Some("agent") {
                        issue.assignee_id.clone()
                    } else {
                        None
                    }
                })
                .ok_or_else(|| "请先为该 Issue 指派一个 Agent".to_string())?;

            let raw_agent = st
                .agents
                .iter()
                .find(|a| a.id == target_agent_id)
                .cloned()
                .ok_or_else(|| format!("未找到 Agent: {}", target_agent_id))?;
            let agent = bind_agent_to_workspace(&raw_agent, workspace)?;

            let run_seq = st.next_run_seq;
            st.next_run_seq += 1;
            let run_id = format!("arun-{}-{}", run_seq, now);
            let trigger = req.trigger.unwrap_or_else(|| "manual".into());
            let keep_status = is_comment_reply_trigger(&trigger);

            // Resolve optional Supervisor Agent: only active for non-comment dispatches when explicitly configured.
            let supervisor = if !keep_status {
                issue
                    .supervisor_agent_id
                    .as_deref()
                    .and_then(|sid| st.agents.iter().find(|a| a.id == sid).cloned())
                    .and_then(|sup| bind_agent_to_workspace(&sup, workspace).ok())
            } else {
                None
            };
            let is_supervised = supervisor.is_some();

            let sess_key = session_storage_key(&issue.id, &agent.id);
            let host_key = agent_host_key(&agent);
            let saved_session_id = if req.fresh_session || !provider_supports_session_resume(&agent.provider) {
                None
            } else {
                st.sessions.get(&sess_key).and_then(|rec| {
                    if rec.provider == agent.provider
                        && rec.host_key == host_key
                        && !rec.session_id.trim().is_empty()
                    {
                        Some(rec.session_id.clone())
                    } else {
                        None
                    }
                })
            };
            let resumed = saved_session_id.is_some();

            // Workflow rule: comment / @mention triggers keep the Issue's current status
            // (e.g. In Review stays In Review); full workflow triggers transition Backlog/Todo -> InProgress.
            if let Some(issue_mut) = st.issues.iter_mut().find(|i| i.id == req.issue_id) {
                if !keep_status && matches!(issue_mut.status, IssueStatus::Backlog | IssueStatus::Todo) {
                    let prev = issue_mut.status.clone();
                    issue_mut.status = IssueStatus::InProgress;
                    issue_mut.activities.push(IssueActivity {
                        id: format!("act-{}-{}", now, issue_mut.activities.len() + 1),
                        kind: "status_changed".into(),
                        actor_name: agent.name.clone(),
                        summary: format!("开始执行，状态从 {} → In Progress", prev.label()),
                        from_status: Some(prev),
                        to_status: Some(IssueStatus::InProgress),
                        handoff_agent_id: Some(agent.id.clone()),
                        created_at_ms: now,
                    });
                }
                let sup_suffix = supervisor
                    .as_ref()
                    .map(|s| format!(" · 监控: {}", s.name))
                    .unwrap_or_default();
                issue_mut.activities.push(IssueActivity {
                    id: format!("act-{}-{}", now, issue_mut.activities.len() + 1),
                    kind: "run_started".into(),
                    actor_name: agent.name.clone(),
                    summary: if resumed {
                        format!("续接会话运行 ({}{})", trigger, sup_suffix)
                    } else {
                        format!("启动 Agent 运行 ({}{})", trigger, sup_suffix)
                    },
                    from_status: None,
                    to_status: None,
                    handoff_agent_id: Some(agent.id.clone()),
                    created_at_ms: now,
                });
                issue_mut.updated_at_ms = now;
            }

            let run = AgentRun {
                run_id: run_id.clone(),
                workspace_id: issue
                    .workspace_id
                    .clone()
                    .or_else(|| Some(workspace.workspace_id.clone())),
                issue_id: issue.id.clone(),
                issue_identifier: issue.identifier.clone(),
                agent_id: agent.id.clone(),
                agent_name: agent.name.clone(),
                provider: agent.provider.clone(),
                trigger,
                status: AgentRunStatus::Running,
                started_at_ms: now,
                ended_at_ms: None,
                exit_code: None,
                changed_files: Vec::new(),
                summary: None,
                session_id: saved_session_id.clone(),
                resumed_session: resumed,
                remote_detached: None,
                phase: if is_supervised { Some("worker".into()) } else { None },
                round: if is_supervised { Some(1) } else { None },
                transport: None,
                quota_wait: None,
                logs: Vec::new(),
            };

            st.runs.insert(0, run.clone());
            if st.runs.len() > MAX_STORED_RUNS {
                st.runs.truncate(MAX_STORED_RUNS);
            }
            let _ = save_persisted(&self.state_path, &st);
            (issue, agent, supervisor, run, saved_session_id)
        };

        let cancel_flag = Arc::new(AtomicBool::new(false));
        let wake_now_flag = Arc::new(AtomicBool::new(false));
        let pid_slot: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));
        let remote_kill_slot: Arc<Mutex<Option<(SshTargetConfig, String)>>> =
            Arc::new(Mutex::new(None));
        let steer_tx_slot: Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>> =
            Arc::new(Mutex::new(None));
        let is_acp_flag = Arc::new(AtomicBool::new(false));
        {
            let mut active = self.active_runs.lock().unwrap_or_else(|e| e.into_inner());
            active.insert(
                run_summary.run_id.clone(),
                ActiveAgentRunControl {
                    cancel_flag: cancel_flag.clone(),
                    wake_now_flag: wake_now_flag.clone(),
                    pid: pid_slot.clone(),
                    remote_kill_target: remote_kill_slot.clone(),
                    steer_tx: steer_tx_slot.clone(),
                    is_acp: is_acp_flag.clone(),
                    issue_id: issue_snapshot.id.clone(),
                    provider: agent_profile.provider.clone(),
                },
            );
        }

        let _ = app.emit(
            "ade-event",
            AdeStreamEvent::RunStarted {
                run: run_summary.clone(),
            },
        );
        self.emit_snapshot(app);

        let manager = self.clone();
        let app_clone = app.clone();
        let ws_clone = workspace.clone();
        let prompt_note = req.prompt_note;
        let fresh_session = req.fresh_session;
        let run_id = run_summary.run_id.clone();
        let run_trigger = run_summary.trigger.clone();

        if let Some(supervisor_agent) = supervisor_profile {
            thread::spawn(move || {
                execute_supervised_loop(
                    manager,
                    app_clone,
                    ws_clone,
                    runtimes,
                    issue_snapshot,
                    agent_profile,
                    supervisor_agent,
                    run_id,
                    run_trigger,
                    prompt_note,
                    resume_session_id,
                    fresh_session,
                    now,
                    cancel_flag,
                    wake_now_flag,
                    pid_slot,
                    remote_kill_slot,
                    steer_tx_slot,
                    is_acp_flag,
                );
            });
        } else {
            thread::spawn(move || {
                execute_agent_run(
                    manager,
                    app_clone,
                    ws_clone,
                    runtimes,
                    issue_snapshot,
                    agent_profile,
                    run_id,
                    run_trigger,
                    prompt_note,
                    resume_session_id,
                    fresh_session,
                    0,
                    1,
                    None,
                    cancel_flag,
                    wake_now_flag,
                    pid_slot,
                    remote_kill_slot,
                    steer_tx_slot,
                    is_acp_flag,
                );
            });
        }

        Ok(run_summary)
    }

    pub fn cancel_run(&self, run_id: &str) -> Result<(), String> {
        let (pid_to_kill, remote_target, is_acp, pid_arc) = {
            let active = self.active_runs.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let Some(ctrl) = active.get(run_id) else {
                return Err("该 Agent 任务未在运行中".into());
            };
            ctrl.cancel_flag.store(true, Ordering::SeqCst);
            let local_pid = ctrl.pid.lock().ok().and_then(|g| *g);
            let remote = ctrl.remote_kill_target.lock().ok().and_then(|g| g.clone());
            let acp = ctrl.is_acp.load(Ordering::SeqCst);
            (local_pid, remote, acp, ctrl.pid.clone())
        };

        if let Some(pid) = pid_to_kill {
            if is_acp {
                // ACP sessions handle cancel_flag gracefully via JSON-RPC `session/cancel`.
                // Spawn a safety watchdog to force-kill only if graceful shutdown stalls past 3.5s.
                thread::spawn(move || {
                    thread::sleep(std::time::Duration::from_millis(3500));
                    if pid_arc.lock().ok().and_then(|g| *g) == Some(pid) {
                        kill_process_tree(pid);
                    }
                });
            } else {
                kill_process_tree(pid);
            }
        }
        if let Some((ssh, remote_dir)) = remote_target {
            thread::spawn(move || {
                kill_detached_remote_run(&ssh, &remote_dir);
            });
        }
        Ok(())
    }

    pub fn steer_run(
        &self,
        app: &AppHandle,
        run_id: &str,
        message: String,
        attachments: Vec<ImageAttachment>,
    ) -> Result<(), String> {
        let trimmed = message.trim().to_string();
        let image_paths: Vec<String> = attachments
            .iter()
            .map(|a| a.path.trim().to_string())
            .filter(|p| !p.is_empty() && Path::new(p).is_file())
            .collect();
        if trimmed.is_empty() && image_paths.is_empty() {
            return Err("插话内容和图片不能同时为空".into());
        }
        let (tx, issue_id) = {
            let active = self.active_runs.lock().map_err(|_| "ADE 状态锁异常".to_string())?;
            let Some(ctrl) = active.get(run_id) else {
                return Err("该 Agent 任务未在运行中".into());
            };
            let tx = ctrl
                .steer_tx
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .ok_or_else(|| "当前任务未运行在双向长会话模式（ACP / Codex App Server），暂不支持中途插话".to_string())?;
            (tx, ctrl.issue_id.clone())
        };

        tx.send(SteerPayload {
            message: trimmed.clone(),
            image_paths: image_paths.clone(),
        })
        .map_err(|_| "双向会话已结束，无法发送中途插话".to_string())?;

        // Record steer in the Issue activity timeline (without creating a human comment
        // that would trigger Supervised Mode's HumanCommented abort).
        if let Ok(mut st) = self.state.lock() {
            if let Some(issue) = st.issues.iter_mut().find(|i| i.id == issue_id) {
                let now = now_ms();
                issue.updated_at_ms = now;
                let summary_body = if trimmed.is_empty() {
                    format!("附带 {} 张图片", image_paths.len())
                } else if !image_paths.is_empty() {
                    format!("{} (+{} 张图片)", truncate_chars(&trimmed, 120), image_paths.len())
                } else {
                    truncate_chars(&trimmed, 120)
                };
                issue.activities.push(IssueActivity {
                    id: format!("act-{}-{}", now, issue.activities.len() + 1),
                    kind: "steered".into(),
                    actor_name: "Developer".into(),
                    summary: format!("⚡ 中途插话 (Steer): {}", summary_body),
                    from_status: None,
                    to_status: None,
                    handoff_agent_id: None,
                    created_at_ms: now,
                });
                let _ = save_persisted(&self.state_path, &st);
            }
        }
        self.emit_snapshot(app);
        Ok(())
    }

    pub fn save_image_attachment(
        &self,
        req: SaveImageAttachmentRequest,
    ) -> Result<ImageAttachment, String> {
        const MAX_IMAGE_BYTES: usize = 20 * 1024 * 1024;
        let raw_b64 = req
            .data_base64
            .split_once(',')
            .map(|(_, rest)| rest)
            .unwrap_or(&req.data_base64);
        let bytes = base64_decode(raw_b64)?;
        if bytes.is_empty() {
            return Err("图片数据为空".into());
        }
        if bytes.len() > MAX_IMAGE_BYTES {
            return Err(format!(
                "图片超过 20MB 限制（当前 {:.1} MB）",
                bytes.len() as f64 / (1024.0 * 1024.0)
            ));
        }

        let mime = normalize_image_mime(&req.mime_type, &req.file_name);
        let ext = image_extension_for_mime(&mime);
        let dir = self.attachments_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("创建图片附件目录失败: {}", e))?;

        let now = now_ms();
        let seq = ATTACHMENT_SEQ.fetch_add(1, Ordering::Relaxed);
        let id = format!("img-{}-{}", now, seq);
        let target = dir.join(format!("{}.{}", id, ext));
        fs::write(&target, &bytes).map_err(|e| format!("写入图片附件失败: {}", e))?;

        let clean_name = sanitize_attachment_name(&req.file_name, &id, ext);
        Ok(ImageAttachment {
            id,
            file_name: clean_name,
            mime_type: mime,
            path: target.to_string_lossy().to_string(),
            size_bytes: bytes.len() as u64,
            created_at_ms: now,
        })
    }

    pub fn read_image_attachment(&self, raw_path: &str) -> Result<String, String> {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            return Err("图片路径为空".into());
        }
        if trimmed.starts_with("data:image/") {
            return Ok(trimmed.to_string());
        }
        let dir = self.attachments_dir();
        let canon_dir = fs::canonicalize(&dir)
            .map_err(|_| "附件目录不存在".to_string())?;
        let canon_file = fs::canonicalize(trimmed)
            .map_err(|_| "图片文件不存在或已被移除".to_string())?;
        if !canon_file.starts_with(&canon_dir) {
            return Err("拒绝读取附件目录以外的文件".into());
        }
        let bytes = fs::read(&canon_file).map_err(|e| format!("读取图片失败: {}", e))?;
        let ext = canon_file
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("png");
        let mime = mime_for_image_ext(ext);
        Ok(format!("data:{};base64,{}", mime, base64_encode(&bytes)))
    }

    fn attachments_dir(&self) -> PathBuf {
        self.state_path
            .parent()
            .unwrap_or_else(|| Path::new("."))
            .join("attachments")
    }

    fn emit_snapshot(&self, app: &AppHandle) {
        let snap = self.snapshot();
        let _ = app.emit("ade-event", AdeStreamEvent::SnapshotUpdated { snapshot: snap });
    }
}

pub fn get_workspace_diff(workspace: &WorkspaceSnapshot) -> WorkspaceDiffInfo {
    let root = &workspace.project_root;
    if !workspace.health.has_git {
        return WorkspaceDiffInfo {
            available: false,
            branch: String::new(),
            changed_files: Vec::new(),
            diff_stat: String::new(),
        };
    }

    let changed_files = collect_git_changed_files(root);
    let diff_stat = silent_command("git")
        .args(["-C", root, "diff", "HEAD", "--stat"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .or_else(|| {
            silent_command("git")
                .args(["-C", root, "diff", "--stat"])
                .output()
                .ok()
                .filter(|o| o.status.success())
        })
        .map(|o| decode_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    WorkspaceDiffInfo {
        available: true,
        branch: workspace.git.branch.clone(),
        changed_files,
        diff_stat,
    }
}

fn is_safe_workspace_rel_path(rel: &str) -> bool {
    let trimmed = rel.trim();
    if trimmed.is_empty() {
        return false;
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return false;
    }
    p.components().all(|c| {
        matches!(
            c,
            std::path::Component::Normal(_) | std::path::Component::CurDir
        )
    })
}

fn truncate_diff_text(raw: &str, max_lines: usize, max_bytes: usize) -> (String, bool) {
    let mut out = String::new();
    let mut truncated = false;
    for (idx, line) in raw.lines().enumerate() {
        if idx >= max_lines || out.len() + line.len() + 1 > max_bytes {
            truncated = true;
            break;
        }
        if idx > 0 {
            out.push('\n');
        }
        out.push_str(line);
    }
    (out, truncated)
}

pub fn get_workspace_file_diff(
    workspace: &WorkspaceSnapshot,
    rel_path: &str,
) -> WorkspaceFileDiff {
    let clean_path = rel_path.trim().replace('\\', "/");
    if !workspace.health.has_git || !is_safe_workspace_rel_path(&clean_path) {
        return WorkspaceFileDiff {
            path: clean_path,
            available: false,
            is_untracked: false,
            is_binary: false,
            truncated: false,
            diff: String::new(),
        };
    }
    let root = &workspace.project_root;
    let diff_out = silent_command("git")
        .args([
            "-C",
            root,
            "diff",
            "--no-color",
            "--unified=3",
            "HEAD",
            "--",
            &clean_path,
        ])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .or_else(|| {
            silent_command("git")
                .args([
                    "-C",
                    root,
                    "diff",
                    "--no-color",
                    "--unified=3",
                    "--",
                    &clean_path,
                ])
                .output()
                .ok()
                .filter(|o| o.status.success())
        })
        .map(|o| decode_lossy(&o.stdout))
        .unwrap_or_default();

    if !diff_out.trim().is_empty() {
        let is_binary = diff_out.contains("Binary files ")
            || diff_out.contains("GIT binary patch");
        let (diff, truncated) = truncate_diff_text(&diff_out, 800, 96 * 1024);
        return WorkspaceFileDiff {
            path: clean_path,
            available: true,
            is_untracked: false,
            is_binary,
            truncated,
            diff,
        };
    }

    // Untracked new file fallback: synthesize a unified diff safely.
    let abs = Path::new(root).join(&clean_path);
    if abs.is_file() {
        if let Ok(bytes) = std::fs::read(&abs) {
            let probe_len = bytes.len().min(4096);
            if bytes[..probe_len].contains(&0) {
                return WorkspaceFileDiff {
                    path: clean_path,
                    available: true,
                    is_untracked: true,
                    is_binary: true,
                    truncated: false,
                    diff: String::new(),
                };
            }
            let text = decode_lossy(&bytes);
            let lines: Vec<&str> = text.lines().collect();
            let mut synth = format!(
                "--- /dev/null\n+++ b/{}\n@@ -0,0 +1,{} @@\n",
                clean_path,
                lines.len()
            );
            let mut truncated = false;
            for (idx, line) in lines.iter().enumerate() {
                if idx >= 800 || synth.len() + line.len() + 2 > 96 * 1024 {
                    truncated = true;
                    break;
                }
                synth.push('+');
                synth.push_str(line);
                synth.push('\n');
            }
            return WorkspaceFileDiff {
                path: clean_path,
                available: true,
                is_untracked: true,
                is_binary: false,
                truncated,
                diff: synth.trim_end().to_string(),
            };
        }
    }

    WorkspaceFileDiff {
        path: clean_path,
        available: true,
        is_untracked: false,
        is_binary: false,
        truncated: false,
        diff: String::new(),
    }
}

// ---------- Session & Comment Routing Helpers ----------

struct CommentDispatchPlan {
    agent_id: String,
    trigger: String,
    prompt_note: String,
    fresh_session: bool,
}

fn session_storage_key(issue_id: &str, agent_id: &str) -> String {
    format!("{}::{}", issue_id, agent_id)
}

pub(crate) fn active_codex_cloud(agent: &AgentProfile) -> Option<&CodexCloudConfig> {
    if agent.provider != AgentProvider::Codex || active_ssh(agent.ssh.as_ref()).is_some() {
        return None;
    }
    agent.codex_cloud.as_ref().filter(|c| c.enabled)
}

fn normalize_codex_cloud_config(cfg: Option<CodexCloudConfig>) -> Option<CodexCloudConfig> {
    let mut c = cfg?;
    c.env_id = c.env_id.trim().to_string();
    c.label = c.label.trim().to_string();
    if !c.enabled && c.env_id.is_empty() && c.label.is_empty() {
        return None;
    }
    // Auto-resolve a display name (e.g. "SoulRogue") to the real server environment ID (`...~asenvcfg_...`)
    // and populate a friendly label if the user only pasted an ID.
    if !c.env_id.is_empty() {
        let discovered = crate::codex_app_server::discover_codex_cloud_environments();
        if let Some(matched) = discovered
            .iter()
            .find(|e| e.id == c.env_id || e.name.eq_ignore_ascii_case(&c.env_id))
        {
            c.env_id = matched.id.clone();
            if c.label.is_empty() {
                c.label = matched.name.clone();
            }
        }
    }
    Some(c)
}

fn codex_cloud_display_label(cloud: &CodexCloudConfig) -> String {
    if !cloud.label.is_empty() {
        cloud.label.clone()
    } else if !cloud.env_id.is_empty() {
        cloud.env_id.clone()
    } else {
        "默认云环境".to_string()
    }
}

/// Remove local flags and raw effort overrides. Cloud receives one normalized --effort.
fn strip_cloud_incompatible_flags(args: &[String]) -> Vec<String> {
    const VALUE_FLAGS: &[&str] = &[
        "-c",
        "--config",
        "--effort",
        "--service-tier",
        "--sandbox",
        "-s",
        "--ask-for-approval",
        "-a",
        "--profile",
        "-p",
        "--add-dir",
        "--remote",
        "--remote-auth-token-env",
        "--output-schema",
        "--local-provider",
        "--cloud",
        "--env",
    ];
    const BOOL_FLAGS: &[&str] = &[
        "--cloud",
        "--dangerously-bypass-approvals-and-sandbox",
        "--approve-for-me",
        "--full-auto",
        "--worktree",
        "--search",
        "--oss",
        "--trust",
        "--ephemeral",
        "--ignore-rules",
    ];

    let mut out = Vec::with_capacity(args.len());
    let mut i = 0;
    while i < args.len() {
        let tok = args[i].as_str();
        if tok == "--cloud" || BOOL_FLAGS.contains(&tok) {
            i += 1;
            continue;
        }
        if VALUE_FLAGS.contains(&tok) {
            i += 2;
            continue;
        }
        let is_eq_incompatible = VALUE_FLAGS
            .iter()
            .any(|f| tok.starts_with(&format!("{}=", f)));
        if is_eq_incompatible {
            i += 1;
            continue;
        }
        out.push(args[i].clone());
        i += 1;
    }
    out
}

pub(crate) fn is_agent_compatible_with_workspace(
    agent: &AgentProfile,
    workspace: &WorkspaceSnapshot,
) -> bool {
    match &workspace.workspace_target {
        WorkspaceTarget::Local { .. } => true,
        WorkspaceTarget::Ssh { .. } => true,
        WorkspaceTarget::CodexCloud { .. } => agent.provider == AgentProvider::Codex,
    }
}

/// Deep-module binding: projects a pure global Agent role onto the Issue's Workspace target.
/// - Local workspace  -> runs locally on `workspace.project_root` (strips any legacy ssh/cloud)
/// - SSH workspace    -> attaches the workspace's SSH host & `remote_cwd`
/// - Cloud workspace  -> enforces `AgentProvider::Codex` and attaches the workspace's `env_id`
pub(crate) fn bind_agent_to_workspace(
    agent: &AgentProfile,
    workspace: &WorkspaceSnapshot,
) -> Result<AgentProfile, String> {
    let mut effective = agent.clone();
    match &workspace.workspace_target {
        WorkspaceTarget::Local { .. } => {
            effective.ssh = None;
            effective.codex_cloud = None;
            Ok(effective)
        }
        WorkspaceTarget::Ssh {
            host,
            user,
            port,
            identity_file,
            remote_cwd,
        } => {
            effective.ssh = Some(SshTargetConfig {
                enabled: true,
                host: host.clone(),
                user: user.clone(),
                port: *port,
                identity_file: identity_file.clone(),
                remote_cwd: remote_cwd.clone(),
            });
            effective.codex_cloud = None;
            Ok(effective)
        }
        WorkspaceTarget::CodexCloud { env_id, label } => {
            if agent.provider != AgentProvider::Codex {
                return Err(format!(
                    "项目「{}」为 Codex Cloud 云端工作空间，仅支持 Codex 类型的 Agent（当前所选「{}」为 {:?}）",
                    workspace.workspace_name, agent.name, agent.provider
                ));
            }
            effective.ssh = None;
            effective.codex_cloud = Some(CodexCloudConfig {
                enabled: true,
                env_id: env_id.clone(),
                label: label.clone(),
            });
            Ok(effective)
        }
    }
}

fn agent_host_key(agent: &AgentProfile) -> String {
    if let Some(ssh) = active_ssh(agent.ssh.as_ref()) {
        return format!("ssh:{}", ssh_cache_key(ssh));
    }
    if let Some(cloud) = active_codex_cloud(agent) {
        let resolved = crate::codex_app_server::resolve_codex_cloud_env_id(&cloud.env_id);
        let env_part = if resolved.is_empty() || resolved == "asenvcfg_base" {
            "default"
        } else {
            resolved.as_str()
        };
        return format!("cloud:{}", env_part);
    }
    "local".to_string()
}

fn is_comment_reply_trigger(trigger: &str) -> bool {
    matches!(trigger, "mention" | "comment")
}

fn provider_supports_session_resume(provider: &AgentProvider) -> bool {
    matches!(
        provider,
        AgentProvider::Cursor
            | AgentProvider::Claude
            | AgentProvider::Codebuddy
            | AgentProvider::Codex
            | AgentProvider::Gemini
            | AgentProvider::Antigravity
    )
}

fn resolve_comment_dispatch(
    issue: &Issue,
    agents: &[AgentProfile],
    raw_body: &str,
    trigger_agent: Option<bool>,
    target_agent_id: Option<&str>,
    fresh_session_flag: bool,
) -> Option<CommentDispatchPlan> {
    let trimmed = raw_body.trim();
    if trimmed.is_empty() {
        return None;
    }

    // `/note` prefix explicitly posts a plain note without waking any Agent
    let lower = trimmed.to_ascii_lowercase();
    if lower == "/note"
        || lower.starts_with("/note ")
        || lower.starts_with("/note\n")
        || trigger_agent == Some(false)
    {
        return None;
    }

    // `/fresh` prefix forces a brand-new CLI session instead of resuming
    let (fresh_session, effective_body) = if lower.starts_with("/fresh ") || lower.starts_with("/fresh\n") {
        (true, trimmed[6..].trim().to_string())
    } else if lower == "/fresh" {
        (true, String::new())
    } else {
        (fresh_session_flag, trimmed.to_string())
    };
    let instruction = if effective_body.is_empty() {
        trimmed.to_string()
    } else {
        effective_body
    };

    // Priority 1: explicit @AgentName mention
    if let Some(mentioned_id) = find_mentioned_agent(&instruction, agents) {
        return Some(CommentDispatchPlan {
            agent_id: mentioned_id,
            trigger: "mention".into(),
            prompt_note: instruction,
            fresh_session,
        });
    }

    // Priority 2: explicit target_agent_id from UI or the Issue's assigned Agent
    let candidate_id = target_agent_id
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            if issue.assignee_type.as_deref() == Some("agent") {
                issue.assignee_id.clone()
            } else {
                None
            }
        })?;

    if !agents.iter().any(|a| a.id == candidate_id) {
        return None;
    }

    Some(CommentDispatchPlan {
        agent_id: candidate_id,
        trigger: "comment".into(),
        prompt_note: instruction,
        fresh_session,
    })
}

fn record_captured_session(
    manager: &AdeManager,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    session_id: &str,
) {
    let trimmed = session_id.trim();
    if trimmed.is_empty() {
        return;
    }
    let key = session_storage_key(issue_id, &agent.id);
    let host_key = agent_host_key(agent);
    let now = now_ms();
    if let Ok(mut st) = manager.state.lock() {
        // Stateless supervisor runs must never overwrite or pollute the Issue's worker session_id
        let is_supervisor_run = st
            .runs
            .iter()
            .find(|r| r.run_id == run_id)
            .and_then(|r| r.phase.as_deref())
            == Some("supervisor");
        if is_supervisor_run {
            return;
        }

        let entry = st.sessions.entry(key).or_insert_with(|| AgentSessionRecord {
            issue_id: issue_id.to_string(),
            agent_id: agent.id.clone(),
            provider: agent.provider.clone(),
            session_id: trimmed.to_string(),
            host_key: host_key.clone(),
            turns: 0,
            updated_at_ms: now,
        });
        let changed = entry.session_id != trimmed
            || entry.provider != agent.provider
            || entry.host_key != host_key;
        entry.provider = agent.provider.clone();
        entry.host_key = host_key;
        entry.session_id = trimmed.to_string();
        entry.updated_at_ms = now;
        if changed || entry.turns == 0 {
            entry.turns = entry.turns.saturating_add(1);
        }
        if let Some(run) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.session_id = Some(trimmed.to_string());
        }
        let _ = save_persisted(&manager.state_path, &st);
    }
}

fn bump_session_turn_on_success(
    manager: &AdeManager,
    issue_id: &str,
    agent_id: &str,
    resumed_used: bool,
) {
    if !resumed_used {
        return;
    }
    let key = session_storage_key(issue_id, agent_id);
    if let Ok(mut st) = manager.state.lock() {
        if let Some(rec) = st.sessions.get_mut(&key) {
            rec.turns = rec.turns.saturating_add(1);
            rec.updated_at_ms = now_ms();
            let _ = save_persisted(&manager.state_path, &st);
        }
    }
}

fn clear_saved_session(manager: &AdeManager, issue_id: &str, agent_id: &str) {
    let key = session_storage_key(issue_id, agent_id);
    if let Ok(mut st) = manager.state.lock() {
        if st.sessions.remove(&key).is_some() {
            let _ = save_persisted(&manager.state_path, &st);
        }
    }
}

fn lookup_saved_session(
    manager: &AdeManager,
    issue_id: &str,
    agent: &AgentProfile,
    host_key: &str,
) -> Option<String> {
    if !provider_supports_session_resume(&agent.provider) {
        return None;
    }
    let key = session_storage_key(issue_id, &agent.id);
    let st = manager.state.lock().ok()?;
    st.sessions.get(&key).and_then(|rec| {
        if rec.provider == agent.provider
            && rec.host_key == host_key
            && !rec.session_id.trim().is_empty()
        {
            Some(rec.session_id.clone())
        } else {
            None
        }
    })
}

// ---------- Quota-Reset Detection & Auto-Resume ----------

const QUOTA_SAFETY_BUFFER_MS: u64 = 45_000;
const QUOTA_MAX_WAIT_MS: u64 = 6 * 3600 * 1000;
const QUOTA_MAX_ATTEMPTS: u32 = 3;
const QUOTA_RESUME_PROMPT: &str = "上次执行因模型额度受限中断，现额度已重置，请从中断处继续完成当前 Issue 的剩余工作，并在完成后给出清晰变更与验证说明。";

#[derive(Debug, Clone, PartialEq, Eq)]
struct QuotaLimitDetection {
    reason: String,
    wait_ms: u64,
    parsed_reset_time: bool,
    exceeds_max_wait: bool,
}

enum QuotaWaitOutcome {
    ResumeNow,
    Cancelled,
}

fn fallback_quota_backoff_ms(next_attempt: u32) -> u64 {
    match next_attempt {
        1 => 10 * 60_000,
        2 => 20 * 60_000,
        _ => 30 * 60_000,
    }
}

fn is_quota_signal_line(line: &LogLine) -> bool {
    let lower = line.text.to_ascii_lowercase();
    const STRONG_SIGNALS: &[&str] = &[
        "usage limit",
        "usage_limit_reached",
        "5-hour limit",
        "5 hour limit",
        "rate limit",
        "rate_limit",
        "quota exceeded",
        "quota exhausted",
        "resource_exhausted",
        "resource exhausted",
        "too many requests",
        "hit your limit",
        "limit reached",
        "insufficient_quota",
        "capacity exhausted",
        "overloaded_error",
    ];
    if STRONG_SIGNALS.iter().any(|s| lower.contains(s)) {
        return true;
    }
    if lower.contains("http 429")
        || lower.contains("status 429")
        || lower.contains("error 429")
        || lower.contains("429 too many")
        || lower.contains("\"code\": 429")
        || lower.contains("\"code\":429")
    {
        return true;
    }
    line.stream == "stderr" && lower.contains("429")
}

fn is_weekly_cap_text(lower: &str) -> bool {
    const WEEKLY_SIGNALS: &[&str] = &[
        "weekly limit",
        "weekly cap",
        "resets monday",
        "resets tuesday",
        "resets wednesday",
        "resets thursday",
        "resets friday",
        "resets saturday",
        "resets sunday",
    ];
    WEEKLY_SIGNALS.iter().any(|s| lower.contains(s))
}

#[cfg(test)]
fn detect_quota_exhaustion(
    logs: &[LogLine],
    now_epoch_ms: u64,
    next_attempt: u32,
) -> Option<QuotaLimitDetection> {
    detect_quota_exhaustion_with_hint(logs, now_epoch_ms, next_attempt, None)
}

fn detect_quota_exhaustion_with_hint(
    logs: &[LogLine],
    now_epoch_ms: u64,
    next_attempt: u32,
    structured_hint: Option<&StructuredQuotaHint>,
) -> Option<QuotaLimitDetection> {
    let start = logs.len().saturating_sub(40);
    let tail = &logs[start..];

    let mut matched_indices: Vec<usize> = Vec::new();
    for (i, line) in tail.iter().enumerate() {
        if is_quota_signal_line(line) {
            matched_indices.push(i);
        }
    }
    let hint_confirmed = structured_hint.is_some_and(|h| h.confirmed_quota_error);
    if matched_indices.is_empty() && !hint_confirmed {
        return None;
    }

    // Prefer stderr match as the display reason, otherwise latest match.
    let reason_raw = if !matched_indices.is_empty() {
        let reason_idx = matched_indices
            .iter()
            .rev()
            .copied()
            .find(|&i| tail[i].stream == "stderr")
            .unwrap_or(*matched_indices.last().unwrap());
        tail[reason_idx].text.trim()
    } else {
        tail.iter()
            .rev()
            .find(|l| l.stream == "stderr" && !l.text.trim().is_empty())
            .map(|l| l.text.trim())
            .unwrap_or_else(|| structured_hint.map(|h| h.source.as_str()).unwrap_or("模型额度受限"))
    };
    let reason = truncate_chars(reason_raw, 240);

    // Combine matched lines and immediate neighbors for reset-time parsing.
    let mut context_parts: Vec<&str> = Vec::new();
    let mut included = vec![false; tail.len()];
    if !matched_indices.is_empty() {
        for &idx in &matched_indices {
            for j in idx.saturating_sub(1)..=(idx + 1).min(tail.len() - 1) {
                if !included[j] {
                    included[j] = true;
                    context_parts.push(tail[j].text.trim());
                }
            }
        }
    } else {
        for line in tail.iter().rev().take(5).rev() {
            context_parts.push(line.text.trim());
        }
    }
    let combined = context_parts.join("\n");
    let combined_lower = combined.to_ascii_lowercase();

    if let Some(hint) = structured_hint {
        if let Some(reset_at_ms) = hint.reset_at_ms {
            if reset_at_ms > now_epoch_ms {
                let wait_ms = reset_at_ms
                    .saturating_sub(now_epoch_ms)
                    .saturating_add(QUOTA_SAFETY_BUFFER_MS);
                let exceeds_max_wait = hint.is_weekly_cap || wait_ms > QUOTA_MAX_WAIT_MS;
                return Some(QuotaLimitDetection {
                    reason,
                    wait_ms,
                    parsed_reset_time: true,
                    exceeds_max_wait,
                });
            }
        } else if hint.is_weekly_cap {
            let parsed_wait = parse_embedded_json_quota_wait_ms(&combined_lower, now_epoch_ms)
                .or_else(|| parse_relative_wait_ms(&combined_lower))
                .or_else(|| parse_iso8601_wait_ms(&combined, now_epoch_ms))
                .or_else(|| parse_clock_reset_wait_ms(&combined_lower, now_epoch_ms));
            return Some(QuotaLimitDetection {
                reason,
                wait_ms: parsed_wait.unwrap_or(QUOTA_MAX_WAIT_MS + 1),
                parsed_reset_time: true,
                exceeds_max_wait: true,
            });
        }
    }

    let parsed_wait = parse_embedded_json_quota_wait_ms(&combined_lower, now_epoch_ms)
        .or_else(|| parse_relative_wait_ms(&combined_lower))
        .or_else(|| parse_iso8601_wait_ms(&combined, now_epoch_ms))
        .or_else(|| parse_clock_reset_wait_ms(&combined_lower, now_epoch_ms));

    if is_weekly_cap_text(&combined_lower) {
        return Some(QuotaLimitDetection {
            reason,
            wait_ms: parsed_wait.unwrap_or(QUOTA_MAX_WAIT_MS + 1),
            parsed_reset_time: true,
            exceeds_max_wait: true,
        });
    }

    match parsed_wait {
        Some(wait_ms) => Some(QuotaLimitDetection {
            reason,
            wait_ms,
            parsed_reset_time: true,
            exceeds_max_wait: wait_ms > QUOTA_MAX_WAIT_MS,
        }),
        None => Some(QuotaLimitDetection {
            reason,
            wait_ms: fallback_quota_backoff_ms(next_attempt),
            parsed_reset_time: false,
            exceeds_max_wait: false,
        }),
    }
}

fn parse_embedded_json_quota_wait_ms(lower: &str, now_epoch_ms: u64) -> Option<u64> {
    let normalized = if lower.contains("\\\"") {
        lower.replace("\\\"", "\"")
    } else {
        lower.to_string()
    };

    for key in ["\"resets_at\":", "\"resetsat\":", "\"reset_at\":"] {
        let mut search_from = 0usize;
        while let Some(rel) = normalized[search_from..].find(key) {
            let start = search_from + rel + key.len();
            let slice = normalized[start..].trim_start();
            search_from = start;
            let digits_len = slice.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits_len == 0 {
                continue;
            }
            if let Ok(raw) = slice[..digits_len].parse::<u64>() {
                let target_ms = if raw < 100_000_000_000 {
                    raw.saturating_mul(1000)
                } else {
                    raw
                };
                if target_ms > now_epoch_ms {
                    return Some(
                        target_ms
                            .saturating_sub(now_epoch_ms)
                            .saturating_add(QUOTA_SAFETY_BUFFER_MS),
                    );
                }
            }
        }
    }

    for key in [
        "\"resets_in_seconds\":",
        "\"resetsinseconds\":",
        "\"retry_after_seconds\":",
        "\"retryafterseconds\":",
    ] {
        let mut search_from = 0usize;
        while let Some(rel) = normalized[search_from..].find(key) {
            let start = search_from + rel + key.len();
            let slice = normalized[start..].trim_start();
            search_from = start;
            let digits_len = slice.bytes().take_while(|b| b.is_ascii_digit()).count();
            if digits_len == 0 {
                continue;
            }
            if let Ok(secs) = slice[..digits_len].parse::<u64>() {
                if secs > 0 {
                    return Some(
                        secs.saturating_mul(1000)
                            .saturating_add(QUOTA_SAFETY_BUFFER_MS),
                    );
                }
            }
        }
    }

    None
}

fn parse_relative_wait_ms(lower: &str) -> Option<u64> {
    const KEYWORDS: &[&str] = &[
        "resets in ",
        "try again in ",
        "retry after ",
        "retry-after: ",
        "retry-after:",
        "retry-after ",
        "wait ",
        " in ",
    ];

    for kw in KEYWORDS {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(kw) {
            let start = search_from + rel + kw.len();
            let slice = lower[start..].trim_start();
            search_from = start;

            // Bare integer after `retry-after:` is seconds per HTTP RFC 9110.
            if kw.contains("retry-after") {
                let digits_len = slice.bytes().take_while(|b| b.is_ascii_digit()).count();
                if digits_len > 0 {
                    let after = slice[digits_len..].trim_start();
                    let next_is_unit = after.starts_with('d')
                        || after.starts_with('h')
                        || after.starts_with('m')
                        || after.starts_with('s');
                    if !next_is_unit {
                        if let Ok(secs) = slice[..digits_len].parse::<u64>() {
                            if secs > 0 {
                                return Some(secs.saturating_mul(1000).saturating_add(QUOTA_SAFETY_BUFFER_MS));
                            }
                        }
                    }
                }
            }

            if let Some(ms) = parse_duration_expr_ms(slice) {
                if ms > 0 {
                    return Some(ms.saturating_add(QUOTA_SAFETY_BUFFER_MS));
                }
            }
        }
    }
    None
}

fn parse_duration_expr_ms(s: &str) -> Option<u64> {
    let mut rest = s;
    let mut total_secs: u64 = 0;
    let mut matched_any = false;

    loop {
        let trimmed = rest.trim_start_matches(|c: char| c.is_ascii_whitespace() || c == ',');
        let trimmed = trimmed.strip_prefix("and ").unwrap_or(trimmed);
        let digits_len = trimmed.bytes().take_while(|b| b.is_ascii_digit()).count();
        if digits_len == 0 {
            break;
        }
        let val: u64 = trimmed[..digits_len].parse().ok()?;
        let after_num = trimmed[digits_len..].trim_start();
        let word_len = after_num
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic())
            .count();
        if word_len == 0 {
            break;
        }
        let unit = &after_num[..word_len];
        let mult: u64 = match unit {
            "d" | "day" | "days" => 86_400,
            "h" | "hr" | "hrs" | "hour" | "hours" => 3_600,
            "m" | "min" | "mins" | "minute" | "minutes" => 60,
            "s" | "sec" | "secs" | "second" | "seconds" => 1,
            _ => break,
        };
        total_secs = total_secs.saturating_add(val.saturating_mul(mult));
        matched_any = true;
        rest = &after_num[word_len..];
    }

    if matched_any {
        Some(total_secs.saturating_mul(1000))
    } else {
        None
    }
}

/// Howard Hinnant's civil-from-days inverse: converts proleptic Gregorian `(y, m, d)` to days since 1970-01-01.
fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = m as u64;
    let d = d as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn parse_iso8601_at(text: &str, i: usize) -> Option<u64> {
    let bytes = text.as_bytes();
    if i + 20 > bytes.len() {
        return None;
    }
    // YYYY-MM-DDTHH:MM:SS
    if bytes[i + 4] != b'-'
        || bytes[i + 7] != b'-'
        || (bytes[i + 10] != b'T' && bytes[i + 10] != b't' && bytes[i + 10] != b' ')
        || bytes[i + 13] != b':'
        || bytes[i + 16] != b':'
    {
        return None;
    }
    let year: i64 = text.get(i..i + 4)?.parse().ok()?;
    let month: u32 = text.get(i + 5..i + 7)?.parse().ok()?;
    let day: u32 = text.get(i + 8..i + 10)?.parse().ok()?;
    let hour: u64 = text.get(i + 11..i + 13)?.parse().ok()?;
    let min: u64 = text.get(i + 14..i + 16)?.parse().ok()?;
    let sec: u64 = text.get(i + 17..i + 19)?.parse().ok()?;
    if !(2020..=2100).contains(&year)
        || !(1..=12).contains(&month)
        || !(1..=31).contains(&day)
        || hour > 23
        || min > 59
        || sec > 59
    {
        return None;
    }
    let mut cursor = i + 19;
    // Skip optional fractional seconds `.123456`
    if bytes.get(cursor) == Some(&b'.') {
        cursor += 1;
        while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
            cursor += 1;
        }
    }
    let tz_offset_secs: i64 = match bytes.get(cursor).copied() {
        Some(b'Z' | b'z') => 0,
        Some(sign @ (b'+' | b'-')) => {
            let th: i64 = text.get(cursor + 1..cursor + 3)?.parse().ok()?;
            let tm_start = if bytes.get(cursor + 3) == Some(&b':') {
                cursor + 4
            } else {
                cursor + 3
            };
            let tm: i64 = text.get(tm_start..tm_start + 2)?.parse().ok()?;
            let total = th * 3600 + tm * 60;
            if sign == b'+' { total } else { -total }
        }
        _ => return None,
    };

    let days = days_from_civil(year, month, day);
    let target_secs = days
        .saturating_mul(86_400)
        .saturating_add((hour * 3600 + min * 60 + sec) as i64)
        .saturating_sub(tz_offset_secs);
    if target_secs <= 0 {
        return None;
    }
    Some((target_secs as u64).saturating_mul(1000))
}

pub(crate) fn parse_iso8601_epoch_ms(text: &str) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    for i in 0..=bytes.len() - 20 {
        if let Some(ms) = parse_iso8601_at(text, i) {
            return Some(ms);
        }
    }
    None
}

fn parse_iso8601_wait_ms(text: &str, now_epoch_ms: u64) -> Option<u64> {
    let bytes = text.as_bytes();
    if bytes.len() < 20 {
        return None;
    }
    for i in 0..=bytes.len() - 20 {
        if let Some(target_ms) = parse_iso8601_at(text, i) {
            if target_ms <= now_epoch_ms {
                continue;
            }
            return Some(
                target_ms
                    .saturating_sub(now_epoch_ms)
                    .saturating_add(QUOTA_SAFETY_BUFFER_MS),
            );
        }
    }
    None
}

#[cfg(target_os = "windows")]
fn local_time_of_day_secs() -> u64 {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe {
        GetLocalTime(&mut st);
    }
    (st.hour as u64) * 3600 + (st.minute as u64) * 60 + (st.second as u64)
}

#[cfg(not(target_os = "windows"))]
fn local_time_of_day_secs() -> u64 {
    (now_ms() / 1000) % 86_400
}

#[cfg(target_os = "windows")]
fn format_clock_time_local(epoch_ms: u64) -> String {
    let now_wall = now_ms();
    let delta_secs = epoch_ms.saturating_sub(now_wall) / 1000;
    let target_tod = (local_time_of_day_secs() + delta_secs) % 86_400;
    let h = target_tod / 3600;
    let m = (target_tod % 3600) / 60;
    let s = target_tod % 60;
    format!("{:02}:{:02}:{:02}", h, m, s)
}

#[cfg(not(target_os = "windows"))]
fn format_clock_time_local(epoch_ms: u64) -> String {
    let tod = (epoch_ms / 1000) % 86_400;
    let h = tod / 3600;
    let m = (tod % 3600) / 60;
    let s = tod % 60;
    format!("{:02}:{:02}:{:02} UTC", h, m, s)
}

fn format_wait_duration(ms: u64) -> String {
    let total_secs = ms / 1000;
    let h = total_secs / 3600;
    let m = (total_secs % 3600) / 60;
    let s = total_secs % 60;
    if h > 0 {
        format!("{}小时{}分", h, m)
    } else if m > 0 {
        format!("{}分{}秒", m, s)
    } else {
        format!("{}秒", s)
    }
}

fn parse_clock_reset_wait_ms(lower: &str, now_epoch_ms: u64) -> Option<u64> {
    parse_clock_reset_wait_ms_with_now(lower, now_epoch_ms, local_time_of_day_secs())
}

fn parse_clock_reset_wait_ms_with_now(
    lower: &str,
    now_epoch_ms: u64,
    local_tod_secs: u64,
) -> Option<u64> {
    const PREFIXES: &[&str] = &[
        "try again at ",
        "retry at ",
        "resets at ",
        "available at ",
        "resets ",
        "until ",
        "after ",
    ];
    let utc_tod_secs = (now_epoch_ms / 1000) % 86_400;

    for prefix in PREFIXES {
        let mut search_from = 0usize;
        while let Some(rel) = lower[search_from..].find(prefix) {
            let start = search_from + rel + prefix.len();
            let slice = lower[start..].trim_start();
            search_from = start;

            let h_len = slice.bytes().take_while(|b| b.is_ascii_digit()).count();
            if h_len == 0 || h_len > 2 {
                continue;
            }
            let raw_hour: u64 = slice[..h_len].parse().ok()?;
            let mut rest = &slice[h_len..];

            let mut minute: u64 = 0;
            let mut has_colon_min = false;
            if let Some(after_colon) = rest.strip_prefix(':') {
                let m_len = after_colon
                    .bytes()
                    .take_while(|b| b.is_ascii_digit())
                    .count();
                if m_len == 2 {
                    minute = after_colon[..m_len].parse().ok()?;
                    if minute > 59 {
                        continue;
                    }
                    has_colon_min = true;
                    rest = &after_colon[m_len..];
                } else {
                    continue;
                }
            }

            let after_time = rest.trim_start();
            let (hour24, after_ampm) = if let Some(r) = after_time.strip_prefix("am") {
                if raw_hour == 0 || raw_hour > 12 {
                    continue;
                }
                let h = if raw_hour == 12 { 0 } else { raw_hour };
                (h, r)
            } else if let Some(r) = after_time.strip_prefix("pm") {
                if raw_hour == 0 || raw_hour > 12 {
                    continue;
                }
                let h = if raw_hour == 12 { 12 } else { raw_hour + 12 };
                (h, r)
            } else if has_colon_min && raw_hour <= 23 {
                (raw_hour, after_time)
            } else {
                continue;
            };

            // Avoid matching partial words like "3pmx"
            if let Some(ch) = after_ampm.chars().next() {
                if ch.is_ascii_alphabetic() && !after_ampm.starts_with("utc") && !after_ampm.starts_with("gmt") {
                    continue;
                }
            }

            let tz_tail = after_ampm.trim_start();
            let is_utc = tz_tail.starts_with("utc") || tz_tail.starts_with("gmt");
            let current_tod = if is_utc { utc_tod_secs } else { local_tod_secs };
            let target_tod = hour24 * 3600 + minute * 60;
            let wait_secs = if target_tod > current_tod.saturating_add(10) {
                target_tod - current_tod
            } else {
                target_tod + 86_400 - current_tod
            };
            return Some(wait_secs.saturating_mul(1000).saturating_add(QUOTA_SAFETY_BUFFER_MS));
        }
    }
    None
}

pub(crate) fn run_command_stdout_with_timeout(
    program: &str,
    args: &[String],
    cwd: Option<&Path>,
    timeout: Duration,
) -> Option<String> {
    let mut cmd = silent_command(program);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = cwd {
        cmd.current_dir(dir);
    }
    let mut child = cmd.spawn().ok()?;
    let pid = child.id();
    let stdout = child.stdout.take()?;
    let reader_handle = thread::spawn(move || {
        let mut buf = Vec::new();
        let mut stdout = stdout;
        let _ = stdout.read_to_end(&mut buf);
        buf
    });

    let start = std::time::Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = reader_handle.join().ok()?;
                if status.success() {
                    return Some(decode_lossy(&bytes));
                }
                return None;
            }
            Ok(None) => {
                if start.elapsed() >= timeout {
                    kill_process_tree(pid);
                    let _ = child.wait();
                    let _ = reader_handle.join();
                    return None;
                }
                thread::sleep(Duration::from_millis(40));
            }
            Err(_) => {
                kill_process_tree(pid);
                let _ = child.wait();
                let _ = reader_handle.join();
                return None;
            }
        }
    }
}

fn parse_agy_reset_timestamp_ms(val: &serde_json::Value, now_epoch_ms: u64) -> Option<u64> {
    if let Some(n) = val
        .as_u64()
        .or_else(|| val.as_i64().filter(|&x| x > 0).map(|x| x as u64))
    {
        let ms = if n < 100_000_000_000 {
            n.saturating_mul(1000)
        } else {
            n
        };
        return (ms > now_epoch_ms).then_some(ms);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        if trimmed.is_empty() {
            return None;
        }
        if let Some(ms) = parse_iso8601_epoch_ms(trimmed) {
            return (ms > now_epoch_ms).then_some(ms);
        }
        if let Ok(n) = trimmed.parse::<u64>() {
            let ms = if n < 100_000_000_000 {
                n.saturating_mul(1000)
            } else {
                n
            };
            return (ms > now_epoch_ms).then_some(ms);
        }
    }
    None
}

fn parse_agy_window_seconds(window_str: &str) -> Option<u64> {
    let trimmed = window_str.trim().to_ascii_lowercase();
    let num_str = trimmed.strip_suffix('s')?;
    num_str.trim().parse::<u64>().ok()
}

fn parse_antigravity_usage_value(stdout: &str) -> Option<serde_json::Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    let has_usage_key = |v: &serde_json::Value| {
        v.get("groups").is_some()
            || v.get("buckets").is_some()
            || v.get("command").is_some()
            || v.get("data").and_then(|d| d.get("groups")).is_some()
            || v.get("usage").and_then(|u| u.get("groups")).is_some()
            || v.get("result").and_then(|r| r.get("groups")).is_some()
    };
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) {
        if has_usage_key(&val) {
            return Some(val);
        }
    }
    for line in trimmed.lines().rev() {
        let lt = line.trim();
        if lt.starts_with('{') && lt.ends_with('}') {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(lt) {
                if has_usage_key(&val) {
                    return Some(val);
                }
            }
        }
    }
    let start = trimmed.find('{')?;
    let end = trimmed.rfind('}')?;
    if end > start {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(&trimmed[start..=end]) {
            if has_usage_key(&val) {
                return Some(val);
            }
        }
    }
    None
}

fn parse_antigravity_usage_json(
    stdout: &str,
    model_id: &str,
    now_epoch_ms: u64,
) -> Option<StructuredQuotaHint> {
    let val = parse_antigravity_usage_value(stdout)?;

    let mut group_pairs: Vec<(String, &serde_json::Value)> = Vec::new();
    let groups_opt = val
        .get("command")
        .and_then(|c| c.get("data"))
        .and_then(|d| d.get("groups"))
        .and_then(|g| g.as_array())
        .or_else(|| val.get("data").and_then(|d| d.get("groups")).and_then(|g| g.as_array()))
        .or_else(|| val.get("usage").and_then(|u| u.get("groups")).and_then(|g| g.as_array()))
        .or_else(|| val.get("result").and_then(|r| r.get("groups")).and_then(|g| g.as_array()))
        .or_else(|| val.get("groups").and_then(|g| g.as_array()));

    if let Some(groups) = groups_opt {
        for g in groups {
            let g_label = [
                g.get("id").and_then(|v| v.as_str()).unwrap_or(""),
                g.get("name").and_then(|v| v.as_str()).unwrap_or(""),
                g.get("displayName").and_then(|v| v.as_str()).unwrap_or(""),
                g.get("display_name").and_then(|v| v.as_str()).unwrap_or(""),
            ]
            .join(" ");
            if let Some(buckets) = g.get("buckets").and_then(|b| b.as_array()) {
                for b in buckets {
                    group_pairs.push((g_label.clone(), b));
                }
            }
        }
    } else if let Some(buckets) = val.get("buckets").and_then(|b| b.as_array()) {
        for b in buckets {
            group_pairs.push((String::new(), b));
        }
    }

    if group_pairs.is_empty() {
        return None;
    }

    let model_lower = model_id.trim().to_ascii_lowercase();
    let preferred_family: Option<&'static str> = if [
        "claude", "sonnet", "opus", "haiku", "gpt", "o1", "o3", "o4", "openai",
    ]
    .iter()
    .any(|k| model_lower.contains(k))
    {
        Some("3p")
    } else if ["gemini", "neon", "carbon", "hydrogen", "orchestrator"]
        .iter()
        .any(|k| model_lower.contains(k))
    {
        Some("gemini")
    } else {
        None
    };

    #[derive(Clone)]
    struct AgyBucket {
        bucket_id: String,
        remaining_fraction: f64,
        reset_at_ms: u64,
        is_weekly: bool,
        matches_family: bool,
    }

    let mut parsed_buckets: Vec<AgyBucket> = Vec::new();
    for (group_label, b) in group_pairs {
        if b.get("disabled").and_then(|v| v.as_bool()) == Some(true) {
            continue;
        }
        let reset_val = b
            .get("resetTime")
            .or_else(|| b.get("reset_time"))
            .or_else(|| b.get("resetsAt"))
            .or_else(|| b.get("resets_at"));
        let Some(reset_at_ms) = reset_val.and_then(|v| parse_agy_reset_timestamp_ms(v, now_epoch_ms))
        else {
            continue;
        };

        let remaining_fraction = b
            .get("remainingFraction")
            .or_else(|| b.get("remaining_fraction"))
            .and_then(|v| v.as_f64())
            .or_else(|| {
                b.get("remainingPercent")
                    .or_else(|| b.get("remaining_percent"))
                    .and_then(|v| v.as_f64())
                    .map(|p| p / 100.0)
            })
            .or_else(|| {
                b.get("usedPercent")
                    .or_else(|| b.get("used_percent"))
                    .and_then(|v| v.as_f64())
                    .map(|p| 1.0 - p / 100.0)
            });
        let Some(remaining_fraction) = remaining_fraction else {
            continue;
        };

        let bucket_id = b
            .get("bucketId")
            .or_else(|| b.get("bucket_id"))
            .or_else(|| b.get("id"))
            .or_else(|| b.get("name"))
            .or_else(|| b.get("window"))
            .and_then(|v| v.as_str())
            .unwrap_or("quota")
            .to_string();
        let window_str = b.get("window").and_then(|v| v.as_str()).unwrap_or("");
        let name_str = b.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let meta_lower = format!("{} {} {}", bucket_id, window_str, name_str).to_ascii_lowercase();

        let is_weekly = meta_lower.contains("week")
            || meta_lower.contains("7d")
            || meta_lower.contains("604800")
            || b.get("windowDurationMins")
                .or_else(|| b.get("window_duration_mins"))
                .and_then(|v| v.as_u64())
                .is_some_and(|m| m >= 1440)
            || parse_agy_window_seconds(window_str).is_some_and(|secs| secs >= 86_400);

        let affinity_hay = format!("{} {}", group_label, bucket_id).to_ascii_lowercase();
        let is_3p = affinity_hay.contains("3p")
            || affinity_hay.contains("claude")
            || affinity_hay.contains("gpt");
        let is_gemini = affinity_hay.contains("gemini");
        let matches_family = match preferred_family {
            Some("3p") => is_3p,
            Some("gemini") => is_gemini && !is_3p,
            _ => true,
        };

        parsed_buckets.push(AgyBucket {
            bucket_id,
            remaining_fraction: remaining_fraction.clamp(0.0, 1.0),
            reset_at_ms,
            is_weekly,
            matches_family,
        });
    }

    if parsed_buckets.is_empty() {
        return None;
    }

    let select_from = |cands: &[&AgyBucket]| -> Option<AgyBucket> {
        let exhausted: Vec<&&AgyBucket> = cands
            .iter()
            .filter(|b| b.remaining_fraction <= 0.01)
            .collect();
        if !exhausted.is_empty() {
            return exhausted
                .into_iter()
                .max_by_key(|b| b.reset_at_ms)
                .map(|b| (*b).clone());
        }
        cands
            .iter()
            .filter(|b| b.remaining_fraction <= 0.10)
            .min_by(|a, b| {
                a.remaining_fraction
                    .partial_cmp(&b.remaining_fraction)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.reset_at_ms.cmp(&a.reset_at_ms))
            })
            .map(|b| (*b).clone())
    };

    let preferred: Vec<&AgyBucket> = parsed_buckets
        .iter()
        .filter(|b| b.matches_family)
        .collect();
    let chosen = if preferred_family.is_some() && !preferred.is_empty() {
        select_from(&preferred).or_else(|| {
            let all: Vec<&AgyBucket> = parsed_buckets.iter().collect();
            select_from(&all)
        })
    } else {
        let all: Vec<&AgyBucket> = parsed_buckets.iter().collect();
        select_from(&all)
    }?;

    let rem_pct = (chosen.remaining_fraction * 100.0).round() as u64;
    Some(StructuredQuotaHint {
        reset_at_ms: Some(chosen.reset_at_ms),
        is_weekly_cap: chosen.is_weekly,
        source: format!(
            "Antigravity agy usage ({}, 剩余 {}%)",
            chosen.bucket_id, rem_pct
        ),
        confirmed_quota_error: true,
    })
}

fn probe_antigravity_quota_hint(
    agent: &AgentProfile,
    runtimes: &[RuntimeInfo],
    working_dir: &Path,
    runtimes_cfg: &RuntimeOverridesConfig,
    now_epoch_ms: u64,
) -> Option<StructuredQuotaHint> {
    if let Some(ssh) = active_ssh(agent.ssh.as_ref()) {
        let resolver = build_remote_cli_resolver(
            &AgentProvider::Antigravity,
            &agent.custom_command,
            runtimes_cfg,
        )
        .ok()?;
        let script = format!(
            "{}; {}; [ -n \"$_CLI\" ] && \"$_CLI\" usage --json",
            remote_path_bootstrap(),
            resolver
        );
        let ssh_exe = resolve_local_ssh_exe();
        let mut args = build_ssh_base_args(ssh);
        args.push(script);
        let stdout = run_command_stdout_with_timeout(&ssh_exe, &args, None, Duration::from_secs(8))?;
        return parse_antigravity_usage_json(&stdout, &agent.model, now_epoch_ms);
    }

    let exe = resolve_existing_runtime_path(&AgentProvider::Antigravity, runtimes, runtimes_cfg)
        .or_else(|| resolve_cli_on_machine("agy"))?;
    let (program, args) = wrap_windows_executable(&exe, vec!["usage".into(), "--json".into()]);
    let stdout =
        run_command_stdout_with_timeout(&program, &args, Some(working_dir), Duration::from_secs(5))?;
    parse_antigravity_usage_json(&stdout, &agent.model, now_epoch_ms)
}

#[allow(clippy::too_many_arguments)]
fn enrich_quota_hint_for_provider(
    agent: &AgentProfile,
    runtimes: &[RuntimeInfo],
    working_dir: &Path,
    runtimes_cfg: &RuntimeOverridesConfig,
    attempt_logs: &[LogLine],
    now_epoch_ms: u64,
    existing_hint: Option<StructuredQuotaHint>,
    on_log: &mut impl FnMut(&str, String),
) -> Option<StructuredQuotaHint> {
    if existing_hint
        .as_ref()
        .and_then(|h| h.reset_at_ms)
        .is_some()
    {
        return existing_hint;
    }
    if agent.provider != AgentProvider::Antigravity {
        return existing_hint;
    }
    let start = attempt_logs.len().saturating_sub(40);
    let has_quota_signal = existing_hint
        .as_ref()
        .is_some_and(|h| h.confirmed_quota_error)
        || attempt_logs[start..].iter().any(is_quota_signal_line);
    if !has_quota_signal {
        return existing_hint;
    }
    if let Some(agy_hint) =
        probe_antigravity_quota_hint(agent, runtimes, working_dir, runtimes_cfg, now_epoch_ms)
    {
        if agy_hint.reset_at_ms.is_some() {
            on_log(
                "system",
                format!("ℹ 已通过 {} 获取精确重置时间戳", agy_hint.source),
            );
            return Some(agy_hint);
        }
    }
    existing_hint
}

fn collect_run_logs_since(manager: &AdeManager, run_id: &str, min_seq: u64) -> Vec<LogLine> {
    let Ok(st) = manager.state.lock() else {
        return Vec::new();
    };
    st.runs
        .iter()
        .find(|r| r.run_id == run_id)
        .map(|r| {
            r.logs
                .iter()
                .filter(|l| l.seq >= min_seq)
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

fn wait_for_quota_reset(
    manager: &AdeManager,
    app: &AppHandle,
    run_id: &str,
    seq: &mut u64,
    quota_wait: &QuotaWaitInfo,
    cancel_flag: &Arc<AtomicBool>,
    wake_now_flag: &Arc<AtomicBool>,
) -> QuotaWaitOutcome {
    {
        if let Ok(mut st) = manager.state.lock() {
            if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                r.status = AgentRunStatus::WaitingQuota;
                r.quota_wait = Some(quota_wait.clone());
            }
            let _ = save_persisted(&manager.state_path, &st);
        }
    }
    let _ = app.emit(
        "ade-event",
        AdeStreamEvent::RunQuotaWaiting {
            run_id: run_id.to_string(),
            quota_wait: quota_wait.clone(),
        },
    );
    manager.emit_snapshot(app);

    let remaining_ms = quota_wait.resume_at_ms.saturating_sub(now_ms());
    let target_clock = format_clock_time_local(quota_wait.resume_at_ms);
    let source_hint = if quota_wait.parsed_reset_time {
        "已解析重置时间并附加 45s 缓冲"
    } else {
        "未解析到明确重置时间，按退避策略等待"
    };
    push_agent_log(
        manager,
        app,
        run_id,
        seq,
        "system",
        format!(
            "⏳ 检测到额度/速率受限（第 {}/{} 次自动续跑）：{}\n   {} · 预计 {} 自动续跑（剩余 {}），可点击「立即重试」或「取消等待」。",
            quota_wait.attempt,
            quota_wait.max_attempts,
            quota_wait.reason,
            source_hint,
            target_clock,
            format_wait_duration(remaining_ms)
        ),
    );

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            if let Ok(mut st) = manager.state.lock() {
                if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                    r.quota_wait = None;
                }
                let _ = save_persisted(&manager.state_path, &st);
            }
            return QuotaWaitOutcome::Cancelled;
        }
        if wake_now_flag.swap(false, Ordering::SeqCst) {
            if let Ok(mut st) = manager.state.lock() {
                if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                    r.status = AgentRunStatus::Running;
                    r.quota_wait = None;
                }
                let _ = save_persisted(&manager.state_path, &st);
            }
            let _ = app.emit(
                "ade-event",
                AdeStreamEvent::RunResumed {
                    run_id: run_id.to_string(),
                },
            );
            manager.emit_snapshot(app);
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                "⚡ 收到手动立即重试指令，提前唤醒续跑…".into(),
            );
            return QuotaWaitOutcome::ResumeNow;
        }
        if now_ms() >= quota_wait.resume_at_ms {
            if let Ok(mut st) = manager.state.lock() {
                if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                    r.status = AgentRunStatus::Running;
                    r.quota_wait = None;
                }
                let _ = save_persisted(&manager.state_path, &st);
            }
            let _ = app.emit(
                "ade-event",
                AdeStreamEvent::RunResumed {
                    run_id: run_id.to_string(),
                },
            );
            manager.emit_snapshot(app);
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                "↻ 额度冷却结束，正在自动续跑会话…".into(),
            );
            return QuotaWaitOutcome::ResumeNow;
        }
        thread::sleep(std::time::Duration::from_millis(500));
    }
}

// ---------- Agent Execution Pipeline ----------

struct AcpLocalTurnOutcome {
    status: AgentRunStatus,
    exit_code: Option<i32>,
    output_lines: Vec<String>,
    guard_interrupted_reason: Option<String>,
    quota_hint: Option<StructuredQuotaHint>,
}

fn mark_run_transport(
    manager: &AdeManager,
    app: &AppHandle,
    run_id: &str,
    transport: &str,
) {
    if let Ok(mut st) = manager.state.lock() {
        if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            r.transport = Some(transport.to_string());
        }
        let _ = save_persisted(&manager.state_path, &st);
    }
    manager.emit_snapshot(app);
}

enum LiveSessionClient {
    Acp(AcpSessionClient),
    CodexAppServer(CodexAppServerClient),
}

impl LiveSessionClient {
    fn transport_key(&self) -> &'static str {
        match self {
            LiveSessionClient::Acp(_) => "acp",
            LiveSessionClient::CodexAppServer(_) => "codex_app_server",
        }
    }

    fn label(&self) -> &'static str {
        match self {
            LiveSessionClient::Acp(_) => "ACP",
            LiveSessionClient::CodexAppServer(_) => "Codex App Server",
        }
    }

    fn resumed(&self) -> bool {
        match self {
            LiveSessionClient::Acp(c) => c.resumed,
            LiveSessionClient::CodexAppServer(c) => c.resumed,
        }
    }

    fn pid(&self) -> u32 {
        match self {
            LiveSessionClient::Acp(c) => c.pid(),
            LiveSessionClient::CodexAppServer(c) => c.pid(),
        }
    }

    fn run_turn<F>(
        &mut self,
        prompt: &str,
        image_paths: &[String],
        output_schema: Option<&serde_json::Value>,
        policy: &AcpPermissionPolicy,
        cancel_flag: &Arc<AtomicBool>,
        steer_rx: Option<&std::sync::mpsc::Receiver<SteerPayload>>,
        on_log: &mut F,
    ) -> AcpTurnResult
    where
        F: FnMut(&str, String),
    {
        match self {
            LiveSessionClient::Acp(c) => {
                c.run_prompt_turn(prompt, image_paths, policy, cancel_flag, steer_rx, on_log)
            }
            LiveSessionClient::CodexAppServer(c) => {
                c.run_turn(
                    prompt,
                    image_paths,
                    output_schema,
                    policy,
                    cancel_flag,
                    steer_rx,
                    on_log,
                )
            }
        }
    }

    fn close(&mut self, pid_slot: &Arc<Mutex<Option<u32>>>) {
        match self {
            LiveSessionClient::Acp(c) => c.close(pid_slot),
            LiveSessionClient::CodexAppServer(c) => c.close(pid_slot),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn try_connect_local_live_session(
    manager: &AdeManager,
    app: &AppHandle,
    runtimes: &[RuntimeInfo],
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    seq: &mut u64,
    working_dir: &Path,
    resume_session_id: Option<&str>,
    readonly_mode: bool,
    pid_slot: &Arc<Mutex<Option<u32>>>,
) -> Option<LiveSessionClient> {
    // 1. Official OpenAI `codex` -> first-class `codex app-server --stdio`
    if let Some(spec) = resolve_codex_app_server_spec(agent, runtimes) {
        return match CodexAppServerClient::connect(
            &spec,
            working_dir,
            &agent.model,
            readonly_mode,
            resume_session_id,
            pid_slot,
        ) {
            Ok(client) => {
                mark_run_transport(manager, app, run_id, "codex_app_server");
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "system",
                    format!(
                        "⚡ 已建立官方 Codex App Server 双向长会话 ({}{}) — 实时审批护栏、异常检测与原生 turn/steer 已启用",
                        spec.preview,
                        if readonly_mode {
                            " · 只读沙箱 + 结构化裁决"
                        } else if client.resumed {
                            " · 已续接线程"
                        } else {
                            ""
                        }
                    ),
                );
                if !readonly_mode {
                    record_captured_session(
                        manager,
                        issue_id,
                        agent,
                        run_id,
                        &client.thread_id,
                    );
                }
                Some(LiveSessionClient::CodexAppServer(client))
            }
            Err(err) => {
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "system",
                    format!(
                        "⚠ Codex App Server 握手失败（{}），自动回退到标准 codex exec 模式",
                        err
                    ),
                );
                None
            }
        };
    }

    // 2. ACP-capable local agents (Cursor / CodeBuddy / Gemini / OpenCode / optional adapters)
    let spec = resolve_acp_launch_spec(agent, runtimes)?;
    match AcpSessionClient::connect(
        &spec,
        working_dir,
        &agent.model,
        readonly_mode,
        resume_session_id,
        pid_slot,
    ) {
        Ok(client) => {
            mark_run_transport(manager, app, run_id, "acp");
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                format!(
                    "⚡ 已建立 ACP 双向长会话 ({}{}) — 实时权限守卫与异常检测已启用",
                    spec.preview,
                    if readonly_mode { " · 只读模式" } else if client.resumed { " · 已续接会话" } else { "" }
                ),
            );
            if !readonly_mode && resume_session_id.is_some() && !client.resumed {
                let reason = client
                    .resume_fallback_reason
                    .as_deref()
                    .unwrap_or("未知原因");
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "system",
                    format!(
                        "⚠ 未能续接旧 ACP 会话（{}），已自动开启新会话并附带 Issue 上下文",
                        reason
                    ),
                );
                if let Ok(mut st) = manager.state.lock() {
                    if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                        r.resumed_session = false;
                    }
                }
            }
            if !readonly_mode {
                record_captured_session(
                    manager,
                    issue_id,
                    agent,
                    run_id,
                    &client.session_id,
                );
            }
            Some(LiveSessionClient::Acp(client))
        }
        Err(err) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                format!("⚠ ACP 握手失败（{}），自动回退到标准 CLI 模式", err),
            );
            None
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_live_session_turn_with_steering(
    client: &mut LiveSessionClient,
    manager: &AdeManager,
    app: &AppHandle,
    run_id: &str,
    seq: &mut u64,
    initial_prompt: &str,
    image_paths: &[String],
    output_schema: Option<&serde_json::Value>,
    policy: &AcpPermissionPolicy,
    cancel_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
    steer_tx_slot: Option<&Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>>>,
    is_acp_flag: &Arc<AtomicBool>,
) -> AcpLocalTurnOutcome {
    if let Ok(mut g) = pid_slot.lock() {
        *g = Some(client.pid());
    }
    is_acp_flag.store(true, Ordering::SeqCst);

    let steer_rx = if let Some(slot) = steer_tx_slot {
        let (tx, rx) = std::sync::mpsc::channel::<SteerPayload>();
        if let Ok(mut g) = slot.lock() {
            *g = Some(tx);
        }
        Some(rx)
    } else {
        None
    };

    let transport_label = client.label();
    let mut prompt = initial_prompt.to_string();
    let mut turn_images: Vec<String> = image_paths.to_vec();
    let mut all_output: Vec<String> = Vec::new();
    let final_status: AgentRunStatus;
    let final_exit_code: Option<i32>;
    let mut guard_interrupted_reason: Option<String> = None;
    let mut quota_hint: Option<StructuredQuotaHint> = None;

    loop {
        let mut on_log = |stream: &str, text: String| {
            push_agent_log(manager, app, run_id, seq, stream, text);
        };
        let turn = client.run_turn(
            &prompt,
            &turn_images,
            output_schema,
            policy,
            cancel_flag,
            steer_rx.as_ref(),
            &mut on_log,
        );
        turn_images.clear();
        if turn.denied_permissions > 0 {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                format!(
                    "🛡 本轮 {} 权限守卫共拦截 {} 次越界操作",
                    transport_label, turn.denied_permissions
                ),
            );
        }
        all_output.extend(turn.stdout_lines);

        match turn.stop_kind {
            AcpTurnStopKind::Steered => {
                if let Some(next_msg) = turn.steer_message {
                    prompt = next_msg;
                    continue;
                }
                final_status = AgentRunStatus::Succeeded;
                final_exit_code = Some(0);
                break;
            }
            AcpTurnStopKind::EndTurn => {
                final_status = AgentRunStatus::Succeeded;
                final_exit_code = Some(0);
                break;
            }
            AcpTurnStopKind::Cancelled => {
                final_status = AgentRunStatus::Cancelled;
                final_exit_code = None;
                break;
            }
            AcpTurnStopKind::GuardInterrupted(reason) => {
                final_status = AgentRunStatus::Failed;
                final_exit_code = Some(1);
                guard_interrupted_reason = Some(reason);
                break;
            }
            AcpTurnStopKind::Failed(err) => {
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "stderr",
                    format!("✖ {} 执行异常: {}", transport_label, err),
                );
                quota_hint = turn.quota_hint;
                final_status = AgentRunStatus::Failed;
                final_exit_code = Some(1);
                break;
            }
        }
    }

    if let Some(slot) = steer_tx_slot {
        if let Ok(mut g) = slot.lock() {
            *g = None;
        }
    }
    is_acp_flag.store(false, Ordering::SeqCst);

    AcpLocalTurnOutcome {
        status: final_status,
        exit_code: final_exit_code,
        output_lines: all_output,
        guard_interrupted_reason,
        quota_hint,
    }
}

#[allow(clippy::too_many_arguments)]
fn execute_agent_run(
    manager: AdeManager,
    app: AppHandle,
    workspace: WorkspaceSnapshot,
    mut runtimes: Vec<RuntimeInfo>,
    issue: Issue,
    agent: AgentProfile,
    run_id: String,
    trigger: String,
    prompt_note: Option<String>,
    mut resume_session_id: Option<String>,
    fresh_session: bool,
    mut quota_attempt: u32,
    initial_seq: u64,
    resume_prompt_override: Option<String>,
    cancel_flag: Arc<AtomicBool>,
    wake_now_flag: Arc<AtomicBool>,
    pid_slot: Arc<Mutex<Option<u32>>>,
    remote_kill_slot: Arc<Mutex<Option<(SshTargetConfig, String)>>>,
    steer_tx_slot: Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>>,
    is_acp_flag: Arc<AtomicBool>,
) {
    let mut seq: u64 = initial_seq;
    let project_dir = PathBuf::from(&workspace.project_root);
    let working_dir = if project_dir.is_dir() {
        project_dir
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };

    let remote_ssh = active_ssh(agent.ssh.as_ref()).cloned();
    let codex_cloud = active_codex_cloud(&agent).cloned();
    let host_key = agent_host_key(&agent);

    let (before_snapshot, before_snapshot_raw) = if let Some(ssh) = &remote_ssh {
        let raw = capture_remote_worktree_snapshot_raw(ssh);
        let parsed = raw.as_deref().map(parse_remote_snapshot_output);
        (parsed, raw)
    } else if codex_cloud.is_some() {
        // Codex Cloud runs inside OpenAI's isolated cloud container; local worktree isn't modified directly.
        (None, None)
    } else if workspace.health.has_git {
        (capture_worktree_snapshot(&workspace.project_root), None)
    } else {
        (None, None)
    };

    if initial_seq <= 1 {
        push_agent_log(
            &manager,
            &app,
            &run_id,
            &mut seq,
            "system",
            format!(
                "▶ Agent [{}] 开始处理 {} — {}",
                agent.name, issue.identifier, issue.title
            ),
        );
        if let Some(ref sid) = resume_session_id {
            let short_sid = if sid.chars().count() > 16 {
                format!("{}…", sid.chars().take(16).collect::<String>())
            } else {
                sid.clone()
            };
            push_agent_log(
                &manager,
                &app,
                &run_id,
                &mut seq,
                "system",
                format!("  ↻ 续接已有 CLI 会话 ({})", short_sid),
            );
        }
        let cwd_log = if let Some(ssh) = &remote_ssh {
            let dir_label = if ssh.remote_cwd.trim().is_empty() {
                "~ (默认主目录)"
            } else {
                ssh.remote_cwd.trim()
            };
            format!(
                "  SSH 远程目标: {}  工作目录: {}（云端脱管模式，关闭本机不影响远端执行）",
                ssh_target_display(ssh),
                dir_label
            )
        } else if let Some(cloud) = &codex_cloud {
            format!(
                "  ☁ OpenAI Codex Cloud 云主机: {}（任务运行在官方云容器，同步至 Codex App / Web）",
                codex_cloud_display_label(cloud)
            )
        } else {
            format!("  工作目录: {}", working_dir.display())
        };
        push_agent_log(&manager, &app, &run_id, &mut seq, "system", cwd_log);
    }

    let full_prompt = build_agent_prompt(&agent, &issue, prompt_note.as_deref(), fresh_session);
    let mut initial_prompt = if let Some(ov) = resume_prompt_override {
        ov
    } else if resume_session_id.is_some() {
        build_resume_prompt(&issue, prompt_note.as_deref())
    } else {
        full_prompt.clone()
    };
    let full_images = collect_turn_image_paths(&issue, false, fresh_session);
    let mut initial_images = if resume_session_id.is_some() {
        collect_turn_image_paths(&issue, true, false)
    } else {
        full_images.clone()
    };
    if initial_seq <= 1 && !initial_images.is_empty() {
        push_agent_log(
            &manager,
            &app,
            &run_id,
            &mut seq,
            "system",
            format!("  🖼 附带 {} 张图片输入", initial_images.len()),
        );
    }

    let remote_runs_root = manager.project_config().remote_runs_dir;
    let protected_fragments = manager.project_config().guardrails.protected_path_fragments;
    let mut actually_resumed = resume_session_id.is_some();
    let mut final_status;
    let mut final_exit_code;
    let mut stdout_capture;

    loop {
        let attempt_log_start_seq = seq;
        let mut used_acp = false;
        let mut live_quota_hint: Option<StructuredQuotaHint> = None;
        let remote_subdir = if quota_attempt == 0 {
            format!("{}/{}", remote_runs_root, run_id)
        } else {
            format!("{}/{}-q{}", remote_runs_root, run_id, quota_attempt)
        };

        let (st_val, ex_val, out_val) = if let Some(ssh) = &remote_ssh {
            mark_run_transport(&manager, &app, &run_id, "cli");
            run_detached_remote_attempt(
                &manager,
                &app,
                ssh,
                &issue.id,
                &agent,
                &run_id,
                &remote_subdir,
                &mut seq,
                &initial_prompt,
                &initial_images,
                resume_session_id.as_deref(),
                before_snapshot_raw.clone(),
                &cancel_flag,
                &pid_slot,
                &remote_kill_slot,
            )
        } else if let Some(mut live_client) = try_connect_local_live_session(
            &manager,
            &app,
            &runtimes,
            &issue.id,
            &agent,
            &run_id,
            &mut seq,
            &working_dir,
            resume_session_id.as_deref(),
            false,
            &pid_slot,
        ) {
            used_acp = true;
            // If resume_session_id was requested but live session fell back to a brand-new session,
            // send full_prompt so the agent gets full Issue context.
            let (acp_prompt, acp_images): (&str, &[String]) =
                if actually_resumed && !live_client.resumed() {
                    actually_resumed = false;
                    (&full_prompt, &full_images)
                } else {
                    (&initial_prompt, &initial_images)
                };
            let policy = AcpPermissionPolicy::for_workspace(
                working_dir.clone(),
                false,
                protected_fragments.clone(),
            );
            let turn = run_live_session_turn_with_steering(
                &mut live_client,
                &manager,
                &app,
                &run_id,
                &mut seq,
                acp_prompt,
                acp_images,
                None,
                &policy,
                &cancel_flag,
                &pid_slot,
                Some(&steer_tx_slot),
                &is_acp_flag,
            );
            live_client.close(&pid_slot);
            live_quota_hint = turn.quota_hint;
            (turn.status, turn.exit_code, turn.output_lines)
        } else {
            mark_run_transport(
                &manager,
                &app,
                &run_id,
                if codex_cloud.is_some() { "codex_cloud" } else { "cli" },
            );
            run_single_attempt(
                &manager,
                &app,
                &runtimes,
                &issue.id,
                &agent,
                &run_id,
                &mut seq,
                &initial_prompt,
                &initial_images,
                resume_session_id.as_deref(),
                &working_dir,
                &cancel_flag,
                &pid_slot,
            )
        };
        final_status = st_val;
        final_exit_code = ex_val;
        stdout_capture = out_val;

        // Quota-reset auto-resume MUST run BEFORE stale-session fallback so we never wipe a valid session_id!
        if final_status == AgentRunStatus::Failed && !cancel_flag.load(Ordering::SeqCst) {
            let attempt_logs = collect_run_logs_since(&manager, &run_id, attempt_log_start_seq);
            let now_ts = now_ms();
            let runtimes_cfg = manager.project_config().runtimes;
            let live_quota_hint = enrich_quota_hint_for_provider(
                &agent,
                &runtimes,
                &working_dir,
                &runtimes_cfg,
                &attempt_logs,
                now_ts,
                live_quota_hint,
                &mut |stream, text| push_agent_log(&manager, &app, &run_id, &mut seq, stream, text),
            );
            if let Some(det) = detect_quota_exhaustion_with_hint(
                &attempt_logs,
                now_ts,
                quota_attempt + 1,
                live_quota_hint.as_ref(),
            ) {
                if manager.auto_resume_on_quota() {
                    if det.exceeds_max_wait {
                        push_agent_log(
                            &manager,
                            &app,
                            &run_id,
                            &mut seq,
                            "system",
                            format!(
                                "⚠ 检测到长周期/周额度上限（预计等待超过 6 小时，跳过自动等待）: {}",
                                det.reason
                            ),
                        );
                        break;
                    } else if quota_attempt < QUOTA_MAX_ATTEMPTS {
                        quota_attempt += 1;
                        let qw = QuotaWaitInfo {
                            resume_at_ms: now_ts.saturating_add(det.wait_ms),
                            detected_at_ms: now_ts,
                            attempt: quota_attempt,
                            max_attempts: QUOTA_MAX_ATTEMPTS,
                            reason: det.reason,
                            parsed_reset_time: det.parsed_reset_time,
                        };
                        match wait_for_quota_reset(
                            &manager,
                            &app,
                            &run_id,
                            &mut seq,
                            &qw,
                            &cancel_flag,
                            &wake_now_flag,
                        ) {
                            QuotaWaitOutcome::Cancelled => {
                                final_status = AgentRunStatus::Cancelled;
                                final_exit_code = None;
                                break;
                            }
                            QuotaWaitOutcome::ResumeNow => {
                                runtimes = detect_local_runtimes(&manager.project_config().runtimes);
                                resume_session_id =
                                    lookup_saved_session(&manager, &issue.id, &agent, &host_key);
                                if resume_session_id.is_some() {
                                    actually_resumed = true;
                                    initial_prompt = QUOTA_RESUME_PROMPT.to_string();
                                    initial_images.clear();
                                } else {
                                    actually_resumed = false;
                                    initial_prompt = full_prompt.clone();
                                    initial_images = full_images.clone();
                                }
                                continue;
                            }
                        }
                    } else {
                        push_agent_log(
                            &manager,
                            &app,
                            &run_id,
                            &mut seq,
                            "system",
                            format!(
                                "⚠ 已达最大自动续跑次数（{}/{}），停止自动等待。",
                                quota_attempt, QUOTA_MAX_ATTEMPTS
                            ),
                        );
                        break;
                    }
                } else {
                    break;
                }
            }
        }

        // Self-healing fallback: if a resumed CLI session expired / failed cleanly before producing output,
        // clear the stale session and retry once as a fresh session with the full Issue context.
        if !used_acp
            && actually_resumed
            && final_status == AgentRunStatus::Failed
            && final_exit_code != Some(-1)
            && !cancel_flag.load(Ordering::SeqCst)
            && stdout_capture.iter().all(|l| l.trim().is_empty())
        {
            clear_saved_session(&manager, &issue.id, &agent.id);
            actually_resumed = false;
            if let Ok(mut st) = manager.state.lock() {
                if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                    r.resumed_session = false;
                    r.session_id = None;
                }
            }
            push_agent_log(
                &manager,
                &app,
                &run_id,
                &mut seq,
                "system",
                "↻ 旧会话已失效，自动回退为全新会话并注入完整 Issue 上下文重试…".into(),
            );
            let retry = if let Some(ssh) = &remote_ssh {
                run_detached_remote_attempt(
                    &manager,
                    &app,
                    ssh,
                    &issue.id,
                    &agent,
                    &run_id,
                    &format!("{}/{}-retry", remote_runs_root, run_id),
                    &mut seq,
                    &full_prompt,
                    &full_images,
                    None,
                    before_snapshot_raw.clone(),
                    &cancel_flag,
                    &pid_slot,
                    &remote_kill_slot,
                )
            } else {
                run_single_attempt(
                    &manager,
                    &app,
                    &runtimes,
                    &issue.id,
                    &agent,
                    &run_id,
                    &mut seq,
                    &full_prompt,
                    &full_images,
                    None,
                    &working_dir,
                    &cancel_flag,
                    &pid_slot,
                )
            };
            final_status = retry.0;
            final_exit_code = retry.1;
            stdout_capture = retry.2;
        }
        break;
    }

    let changed_files = if let Some(ssh) = &remote_ssh {
        match (&before_snapshot, capture_remote_worktree_snapshot(ssh)) {
            (Some(before), Some(after)) => diff_remote_worktree_snapshots(ssh, before, &after),
            _ => Vec::new(),
        }
    } else if workspace.health.has_git {
        match (&before_snapshot, capture_worktree_snapshot(&workspace.project_root)) {
            (Some(before), Some(after)) => {
                diff_worktree_snapshots(&workspace.project_root, before, &after)
            }
            _ => Vec::new(),
        }
    } else {
        Vec::new()
    };

    finalize_agent_run(
        &manager,
        &app,
        &issue.id,
        &agent,
        run_id,
        &trigger,
        actually_resumed,
        final_status,
        final_exit_code,
        stdout_capture,
        changed_files,
    );
}

#[allow(clippy::too_many_arguments)]
fn recover_single_detached_remote_run(
    manager: AdeManager,
    app: AppHandle,
    run: AgentRun,
    agent: AgentProfile,
    detached: RemoteDetachedRun,
    cancel_flag: Arc<AtomicBool>,
    pid_slot: Arc<Mutex<Option<u32>>>,
) {
    let mut seq: u64 = run
        .logs
        .iter()
        .map(|l| l.seq)
        .max()
        .unwrap_or(0)
        .saturating_add(1);

    // Seed stdout capture with already-persisted stdout lines so the final summary covers
    // output received both before and after restart.
    let mut stdout_capture: Vec<String> = run
        .logs
        .iter()
        .filter(|l| l.stream == "stdout")
        .map(|l| l.text.clone())
        .collect();

    push_agent_log(
        &manager,
        &app,
        &run.run_id,
        &mut seq,
        "system",
        format!(
            "↻ 桌面端重启，正在重新连接远端脱管任务 ({}) 并同步结果…",
            ssh_target_display(&detached.ssh)
        ),
    );

    let protocol = StreamProtocol::from_str(&detached.stream_protocol);
    let (final_status, final_exit_code, new_stdout) = monitor_detached_remote_run(
        &manager,
        &app,
        &detached.ssh,
        &detached.remote_dir,
        &run.issue_id,
        &agent,
        &run.run_id,
        &mut seq,
        protocol,
        detached.stdout_byte_offset,
        detached.stderr_byte_offset,
        &cancel_flag,
        &pid_slot,
    );
    stdout_capture.extend(new_stdout);

    let before_snapshot = detached
        .before_snapshot_raw
        .as_deref()
        .map(parse_remote_snapshot_output);
    let changed_files = match (&before_snapshot, capture_remote_worktree_snapshot(&detached.ssh)) {
        (Some(before), Some(after)) => {
            diff_remote_worktree_snapshots(&detached.ssh, before, &after)
        }
        _ => Vec::new(),
    };

    finalize_agent_run(
        &manager,
        &app,
        &run.issue_id,
        &agent,
        run.run_id,
        &run.trigger,
        run.resumed_session,
        final_status,
        final_exit_code,
        stdout_capture,
        changed_files,
    );
}

#[allow(clippy::too_many_arguments)]
fn finalize_agent_run(
    manager: &AdeManager,
    app: &AppHandle,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: String,
    trigger: &str,
    actually_resumed: bool,
    final_status: AgentRunStatus,
    final_exit_code: Option<i32>,
    stdout_capture: Vec<String>,
    changed_files: Vec<String>,
) {
    if final_status == AgentRunStatus::Succeeded {
        bump_session_turn_on_success(manager, issue_id, &agent.id, actually_resumed);
    }

    let ended_at_ms = now_ms();
    let summary = summarize_agent_output(&stdout_capture, &final_status, &changed_files);
    let keep_status = is_comment_reply_trigger(trigger);

    // Finalize state: remove active lock, update run record, post comment & optionally move to InReview
    {
        if let Ok(mut active) = manager.active_runs.lock() {
            active.remove(&run_id);
        }
        if let Ok(mut st) = manager.state.lock() {
            if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                r.status = final_status.clone();
                r.exit_code = final_exit_code;
                r.ended_at_ms = Some(ended_at_ms);
                r.changed_files = changed_files.clone();
                r.summary = Some(summary.clone());
                r.quota_wait = None;
                // Drop large raw git snapshot once diff is finalized so ade_state.json stays lean
                if let Some(ref mut detached) = r.remote_detached {
                    detached.before_snapshot_raw = None;
                }
            }

            if let Some(issue_mut) = st.issues.iter_mut().find(|i| i.id == issue_id) {
                let status_label = match final_status {
                    AgentRunStatus::Succeeded => "执行完成",
                    AgentRunStatus::Failed => "执行失败",
                    AgentRunStatus::Cancelled => "已取消",
                    AgentRunStatus::WaitingQuota => "等待额度重置",
                    AgentRunStatus::Running => "运行中",
                };

                issue_mut.comments.push(IssueComment {
                    id: format!("cmt-{}-{}", ended_at_ms, issue_mut.comments.len() + 1),
                    author_type: "agent".into(),
                    author_id: agent.id.clone(),
                    author_name: agent.name.clone(),
                    body: summary.clone(),
                    attachments: Vec::new(),
                    run_id: Some(run_id.clone()),
                    created_at_ms: ended_at_ms,
                });

                issue_mut.activities.push(IssueActivity {
                    id: format!("act-{}-{}", ended_at_ms, issue_mut.activities.len() + 1),
                    kind: "run_finished".into(),
                    actor_name: agent.name.clone(),
                    summary: format!(
                        "Agent {}（{} 个变更文件）",
                        status_label,
                        changed_files.len()
                    ),
                    from_status: None,
                    to_status: None,
                    handoff_agent_id: Some(agent.id.clone()),
                    created_at_ms: ended_at_ms,
                });

                if !keep_status
                    && final_status == AgentRunStatus::Succeeded
                    && agent.auto_move_to_review
                    && issue_mut.status == IssueStatus::InProgress
                {
                    issue_mut.status = IssueStatus::InReview;
                    issue_mut.activities.push(IssueActivity {
                        id: format!("act-{}-{}", ended_at_ms, issue_mut.activities.len() + 1),
                        kind: "status_changed".into(),
                        actor_name: agent.name.clone(),
                        summary: "执行成功，自动移至 In Review 等待评审".into(),
                        from_status: Some(IssueStatus::InProgress),
                        to_status: Some(IssueStatus::InReview),
                        handoff_agent_id: Some(agent.id.clone()),
                        created_at_ms: ended_at_ms,
                    });
                }

                issue_mut.updated_at_ms = ended_at_ms;
            }

            let _ = save_persisted(&manager.state_path, &st);
        }
    }

    let _ = app.emit(
        "ade-event",
        AdeStreamEvent::RunFinished {
            run_id,
            status: final_status,
            exit_code: final_exit_code,
            ended_at_ms,
            changed_files,
            summary: Some(summary),
        },
    );
    manager.emit_snapshot(app);
}

// ==================== Phase 1: Optional Supervised Acceptance Loop ====================

#[derive(Debug, Clone, PartialEq, Eq)]
enum SupervisorDecision {
    Pass,
    Iterate,
    Takeover,
    Escalate,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SupervisorVerdict {
    verdict: SupervisorDecision,
    summary: String,
    feedback: Option<String>,
    questions: Vec<String>,
}

#[derive(Debug, Clone)]
struct EvidenceDiffBundle {
    diff_stat: String,
    diff_body: String,
    diff_hash: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SupervisionGuard {
    Continue,
    Cancelled,
    HumanSwitchedToManual,
    HumanCommented,
}

fn truncate_chars(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        return text.to_string();
    }
    let prefix: String = text.chars().take(max_chars).collect();
    format!("{}\n…(已截断，超出 {} 字符预算)", prefix, max_chars)
}

fn check_supervision_guard(
    manager: &AdeManager,
    issue_id: &str,
    expected_supervisor_id: &str,
    loop_started_at_ms: u64,
    cancel_flag: &Arc<AtomicBool>,
) -> SupervisionGuard {
    if cancel_flag.load(Ordering::SeqCst) {
        return SupervisionGuard::Cancelled;
    }
    let Ok(st) = manager.state.lock() else {
        return SupervisionGuard::Continue;
    };
    let Some(issue) = st.issues.iter().find(|i| i.id == issue_id) else {
        return SupervisionGuard::Cancelled;
    };
    if issue.supervisor_agent_id.as_deref() != Some(expected_supervisor_id) {
        return SupervisionGuard::HumanSwitchedToManual;
    }
    let has_new_human_comment = issue
        .comments
        .iter()
        .any(|c| c.author_type == "human" && c.created_at_ms > loop_started_at_ms);
    if has_new_human_comment {
        return SupervisionGuard::HumanCommented;
    }
    SupervisionGuard::Continue
}

fn build_readonly_supervisor_profile(supervisor: &AgentProfile) -> AgentProfile {
    let mut profile = supervisor.clone();
    let extra = split_shell_args(&profile.extra_args);
    match profile.provider {
        AgentProvider::Cursor => {
            if !is_cursor_readonly_extra(&extra) {
                profile.extra_args = if profile.extra_args.trim().is_empty() {
                    "--mode=ask".into()
                } else {
                    format!("{} --mode=ask", profile.extra_args.trim())
                };
            }
        }
        AgentProvider::Codex => {
            if active_codex_cloud(&profile).is_none() {
                let mut extra_tokens: Vec<&str> = Vec::new();
                if !has_any_flag(&extra, &["--sandbox", "-s"]) {
                    extra_tokens.push("--sandbox read-only");
                }
                if !has_any_flag(&extra, &["--ephemeral"]) {
                    extra_tokens.push("--ephemeral");
                }
                if !extra_tokens.is_empty() {
                    let appended = extra_tokens.join(" ");
                    profile.extra_args = if profile.extra_args.trim().is_empty() {
                        appended
                    } else {
                        format!("{} {}", profile.extra_args.trim(), appended)
                    };
                }
            }
        }
        AgentProvider::Antigravity => {
            if !has_any_flag(&extra, &["--mode"]) {
                profile.extra_args = if profile.extra_args.trim().is_empty() {
                    "--mode plan".into()
                } else {
                    format!("{} --mode plan", profile.extra_args.trim())
                };
            }
        }
        AgentProvider::Claude => {
            if !has_any_flag(&extra, &["--permission-mode"]) {
                profile.extra_args = if profile.extra_args.trim().is_empty() {
                    "--permission-mode plan".into()
                } else {
                    format!("{} --permission-mode plan", profile.extra_args.trim())
                };
            }
        }
        AgentProvider::Gemini
        | AgentProvider::Codebuddy
        | AgentProvider::Opencode
        | AgentProvider::Custom => {}
    }
    profile
}

fn compute_diff_hash(changed_files: &[String], diff_stat: &str, diff_body: &str) -> u64 {
    let mut sorted = changed_files.to_vec();
    sorted.sort();
    let mut hasher = DefaultHasher::new();
    sorted.hash(&mut hasher);
    diff_stat.hash(&mut hasher);
    diff_body.hash(&mut hasher);
    hasher.finish()
}

fn collect_evidence_diff(
    workspace: &WorkspaceSnapshot,
    remote_ssh: Option<&SshTargetConfig>,
    changed_files: &[String],
) -> EvidenceDiffBundle {
    if let Some(ssh) = remote_ssh {
        return collect_remote_evidence_diff(ssh, changed_files);
    }
    if !workspace.health.has_git {
        let diff_hash = compute_diff_hash(changed_files, "", "");
        return EvidenceDiffBundle {
            diff_stat: String::new(),
            diff_body: String::new(),
            diff_hash,
        };
    }

    let root = &workspace.project_root;
    let mut stat_cmd = silent_command("git");
    stat_cmd.args(["-C", root, "diff", "--stat"]);
    if !changed_files.is_empty() {
        stat_cmd.arg("--");
        for f in changed_files.iter().take(40) {
            stat_cmd.arg(f);
        }
    }
    let diff_stat = stat_cmd
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| decode_lossy(&o.stdout).trim().to_string())
        .unwrap_or_default();

    let mut diff_cmd = silent_command("git");
    diff_cmd.args(["-C", root, "diff", "--unified=3"]);
    if !changed_files.is_empty() {
        diff_cmd.arg("--");
        for f in changed_files.iter().take(30) {
            diff_cmd.arg(f);
        }
    }
    let mut diff_body = diff_cmd
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| decode_lossy(&o.stdout))
        .unwrap_or_default();

    // Include bounded preview of newly created untracked files so Supervisor sees brand-new files too
    if !changed_files.is_empty() && diff_body.chars().count() < MAX_EVIDENCE_DIFF_CHARS {
        let untracked_out = silent_command("git")
            .args(["-C", root, "ls-files", "--others", "--exclude-standard"])
            .output()
            .ok()
            .filter(|o| o.status.success())
            .map(|o| decode_lossy(&o.stdout))
            .unwrap_or_default();
        let untracked_set: HashSet<String> = untracked_out
            .lines()
            .map(|l| l.trim().replace('\\', "/"))
            .filter(|l| !l.is_empty())
            .collect();
        for f in changed_files {
            let norm = f.replace('\\', "/");
            if untracked_set.contains(&norm) {
                let full_path = Path::new(root).join(f);
                if let Ok(content) = fs::read_to_string(&full_path) {
                    let preview = truncate_chars(&content, 3000);
                    diff_body.push_str(&format!("\n--- /dev/null\n+++ b/{}\n{}\n", norm, preview));
                    if diff_body.chars().count() >= MAX_EVIDENCE_DIFF_CHARS {
                        break;
                    }
                }
            }
        }
    }

    let diff_body = truncate_chars(diff_body.trim(), MAX_EVIDENCE_DIFF_CHARS);
    let diff_stat = truncate_chars(&diff_stat, 2000);
    let diff_hash = compute_diff_hash(changed_files, &diff_stat, &diff_body);
    EvidenceDiffBundle {
        diff_stat,
        diff_body,
        diff_hash,
    }
}

fn collect_remote_evidence_diff(
    ssh: &SshTargetConfig,
    changed_files: &[String],
) -> EvidenceDiffBundle {
    let cd_snip = sh_cd_snippet(&ssh.remote_cwd);
    let cwd_prefix = if cd_snip.is_empty() {
        String::new()
    } else {
        format!("{} && ", cd_snip)
    };
    let files_arg = if changed_files.is_empty() {
        String::new()
    } else {
        let escaped: Vec<String> = changed_files.iter().take(25).map(|f| sh_escape(f)).collect();
        format!(" -- {}", escaped.join(" "))
    };
    let remote_cmd = format!(
        "{}git diff --stat{} 2>/dev/null; printf '\\n===DIFF_SPLIT===\\n'; git diff --unified=3{} 2>/dev/null | head -c {}",
        cwd_prefix, files_arg, files_arg, MAX_EVIDENCE_DIFF_CHARS
    );
    let (diff_stat, diff_body) = match run_ssh_capture(ssh, &remote_cmd) {
        Ok(out) if out.status.success() => {
            let raw = decode_lossy(&out.stdout);
            if let Some((s, b)) = raw.split_once("===DIFF_SPLIT===") {
                (
                    truncate_chars(s.trim(), 2000),
                    truncate_chars(b.trim(), MAX_EVIDENCE_DIFF_CHARS),
                )
            } else {
                (String::new(), truncate_chars(raw.trim(), MAX_EVIDENCE_DIFF_CHARS))
            }
        }
        _ => (String::new(), String::new()),
    };
    let diff_hash = compute_diff_hash(changed_files, &diff_stat, &diff_body);
    EvidenceDiffBundle {
        diff_stat,
        diff_body,
        diff_hash,
    }
}

fn build_supervisor_iterate_prompt(
    issue: &Issue,
    supervisor_name: &str,
    review_round: u32,
    feedback: &str,
) -> String {
    format!(
        "监控 Agent「{}」在第 {} 轮验收中提出了以下修改意见，请按意见针对性修复：\n\n{}\n\n原任务目标：{}",
        supervisor_name,
        review_round,
        feedback.trim(),
        issue.title.trim()
    )
}

#[allow(clippy::too_many_arguments)]
fn build_supervisor_evidence_prompt(
    issue: &Issue,
    worker: &AgentProfile,
    changed_files: &[String],
    evidence_diff: &EvidenceDiffBundle,
    worker_summary: &str,
    history_digest: &[String],
    review_round: u32,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    parts.push(
        "你是本 Issue 的只读验收监控 Agent（Supervisor）。严禁修改任何文件、严禁执行写操作命令。\n\
         请仅基于下方提供的交付证据包（Evidence Packet），对照任务目标做出客观、务实的验收裁决。\n\
         裁决规则：\n\
         1. 若交付内容存在明显遗漏、逻辑错误或自检未通过，绝对不能返回 PASS。\n\
         2. 只要核心目标已达成、逻辑正确、无明显缺陷，请直接返回 PASS，不要为无关紧要的风格细节反复打回。\n\
         3. 若需要子 Agent 继续修改，返回 ITERATE 并在 feedback 中给出精准、可执行的修改清单。\n\
         4. 若子 Agent 明显力不从心/改乱方向，返回 TAKEOVER 建议强模型接管。\n\
         5. 若需求存在歧义或需要人类拍板，返回 ESCALATE 并在 questions 中列出清晰问题。\n\n\
         请严格只输出一个 JSON 对象（可用 ```json 包裹）：\n\
         ```json\n\
         {\n\
           \"verdict\": \"PASS\" | \"ITERATE\" | \"TAKEOVER\" | \"ESCALATE\",\n\
           \"summary\": \"1~3 句中文验收结论\",\n\
           \"feedback\": \"仅 ITERATE 时填写具体修改指令，否则为空字符串\",\n\
           \"questions\": [\"仅 ESCALATE 时填写需要人类回答的问题\"]\n\
         }\n\
         ```"
            .to_string(),
    );

    parts.push(format!(
        "## 任务信息（第 {}/{} 轮验收）\n- Issue: {} — {}\n- 执行 Agent: {} ({:?})\n- 描述:\n{}",
        review_round,
        MAX_SUPERVISED_REVIEW_ITERATIONS,
        issue.identifier,
        issue.title.trim(),
        worker.name,
        worker.provider,
        if issue.description.trim().is_empty() {
            "（无补充描述）".to_string()
        } else {
            truncate_chars(issue.description.trim(), 3000)
        }
    ));

    if !history_digest.is_empty() {
        parts.push(format!(
            "## 历史轮次摘要\n{}",
            history_digest.join("\n")
        ));
    }

    let files_text = if changed_files.is_empty() {
        "（工作区无文件变更）".to_string()
    } else {
        changed_files
            .iter()
            .take(50)
            .map(|f| format!("- {}", f))
            .collect::<Vec<_>>()
            .join("\n")
    };
    parts.push(format!("## 变更文件 ({})\n{}", changed_files.len(), files_text));

    if !evidence_diff.diff_stat.is_empty() {
        parts.push(format!("## Diff Stat\n```\n{}\n```", evidence_diff.diff_stat));
    }
    if !evidence_diff.diff_body.is_empty() {
        parts.push(format!("## 关键 Git Diff\n```diff\n{}\n```", evidence_diff.diff_body));
    }

    if !worker_summary.trim().is_empty() {
        parts.push(format!(
            "## 执行 Agent 交付摘要\n{}",
            truncate_chars(worker_summary.trim(), MAX_EVIDENCE_WORKER_SUMMARY_CHARS)
        ));
    }

    parts.join("\n\n")
}

#[derive(Debug, Deserialize)]
struct RawSupervisorVerdictJson {
    verdict: String,
    #[serde(default)]
    summary: String,
    #[serde(default)]
    feedback: Option<String>,
    #[serde(default)]
    questions: Vec<String>,
}

fn parse_supervisor_verdict(stdout_lines: &[String]) -> Result<SupervisorVerdict, String> {
    let full = stdout_lines.join("\n");
    let trimmed = full.trim();
    if trimmed.is_empty() {
        return Err("监控 Agent 未输出任何内容".into());
    }

    // 1. Prefer fenced code blocks (take the last one containing "verdict")
    let mut candidates: Vec<String> = Vec::new();
    let mut rest = trimmed;
    while let Some(open_idx) = rest.find("```") {
        let after_open = &rest[open_idx + 3..];
        let body_start = after_open.find('\n').map(|i| i + 1).unwrap_or(0);
        let after_header = &after_open[body_start..];
        if let Some(close_idx) = after_header.find("```") {
            let block = after_header[..close_idx].trim();
            if block.contains("\"verdict\"") {
                candidates.push(block.to_string());
            }
            rest = &after_header[close_idx + 3..];
        } else {
            break;
        }
    }

    // 2. Fallback: extract balanced top-level `{ ... }` JSON slices containing `"verdict"`
    if candidates.is_empty() {
        for slice in extract_balanced_json_objects(trimmed) {
            if slice.contains("\"verdict\"") {
                candidates.push(slice);
            }
        }
    }

    // Try from the last candidate backwards (models sometimes show examples before their final answer)
    for cand in candidates.iter().rev() {
        if let Ok(raw) = serde_json::from_str::<RawSupervisorVerdictJson>(cand) {
            let decision = match raw.verdict.trim().to_ascii_uppercase().as_str() {
                "PASS" | "APPROVE" | "APPROVED" => SupervisorDecision::Pass,
                "ITERATE" | "REVISE" | "CHANGES_REQUESTED" | "RETRY" => SupervisorDecision::Iterate,
                "TAKEOVER" | "HANDOFF" => SupervisorDecision::Takeover,
                "ESCALATE" | "BLOCKED" | "NEED_HUMAN" => SupervisorDecision::Escalate,
                other => {
                    return Err(format!("监控 Agent 返回了未知裁决值: {}", other));
                }
            };
            let summary = if raw.summary.trim().is_empty() {
                format!("监控 Agent 裁决: {:?}", decision)
            } else {
                raw.summary.trim().to_string()
            };
            let feedback = raw
                .feedback
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let questions: Vec<String> = raw
                .questions
                .into_iter()
                .map(|q| q.trim().to_string())
                .filter(|q| !q.is_empty())
                .collect();
            return Ok(SupervisorVerdict {
                verdict: decision,
                summary,
                feedback,
                questions,
            });
        }
    }

    Err("未能从监控 Agent 输出中解析有效的 JSON 裁决对象".into())
}

fn extract_balanced_json_objects(text: &str) -> Vec<String> {
    let mut results = Vec::new();
    let mut depth: i32 = 0;
    let mut start_byte: Option<usize> = None;
    let mut in_string = false;
    let mut escaped = false;

    for (idx, ch) in text.char_indices() {
        if in_string {
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_string = false;
            }
            continue;
        }
        match ch {
            '"' => in_string = true,
            '{' => {
                if depth == 0 {
                    start_byte = Some(idx);
                }
                depth += 1;
            }
            '}' => {
                if depth > 0 {
                    depth -= 1;
                    if depth == 0 {
                        if let Some(s) = start_byte.take() {
                            results.push(text[s..=idx].to_string());
                        }
                    }
                }
            }
            _ => {}
        }
    }
    results
}

#[allow(clippy::too_many_arguments)]
fn start_followup_supervised_run(
    manager: &AdeManager,
    app: &AppHandle,
    prev_run_id: &str,
    issue: &Issue,
    agent: &AgentProfile,
    trigger: &str,
    phase: &str,
    round: u32,
    resume_session_id: Option<String>,
    cancel_flag: &Arc<AtomicBool>,
    wake_now_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
    remote_kill_slot: &Arc<Mutex<Option<(SshTargetConfig, String)>>>,
    steer_tx_slot: &Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>>,
    is_acp_flag: &Arc<AtomicBool>,
) -> String {
    let now = now_ms();
    let run = {
        let mut st = manager.state.lock().unwrap_or_else(|e| e.into_inner());
        let seq = st.next_run_seq;
        st.next_run_seq += 1;
        let run_id = format!("arun-{}-{}", seq, now);
        let run = AgentRun {
            run_id: run_id.clone(),
            workspace_id: issue.workspace_id.clone(),
            issue_id: issue.id.clone(),
            issue_identifier: issue.identifier.clone(),
            agent_id: agent.id.clone(),
            agent_name: agent.name.clone(),
            provider: agent.provider.clone(),
            trigger: trigger.to_string(),
            status: AgentRunStatus::Running,
            started_at_ms: now,
            ended_at_ms: None,
            exit_code: None,
            changed_files: Vec::new(),
            summary: None,
            session_id: resume_session_id.clone(),
            resumed_session: resume_session_id.is_some(),
            remote_detached: None,
            phase: Some(phase.to_string()),
            round: Some(round),
            transport: None,
            quota_wait: None,
            logs: Vec::new(),
        };
        st.runs.insert(0, run.clone());
        if st.runs.len() > MAX_STORED_RUNS {
            st.runs.truncate(MAX_STORED_RUNS);
        }
        let _ = save_persisted(&manager.state_path, &st);
        run
    };

    // Atomically swap active_runs ownership so no concurrent dispatch can slip in
    // and UI cancel always targets the currently executing run.
    if let Ok(mut active) = manager.active_runs.lock() {
        active.remove(prev_run_id);
        active.insert(
            run.run_id.clone(),
            ActiveAgentRunControl {
                cancel_flag: cancel_flag.clone(),
                wake_now_flag: wake_now_flag.clone(),
                pid: pid_slot.clone(),
                remote_kill_target: remote_kill_slot.clone(),
                steer_tx: steer_tx_slot.clone(),
                is_acp: is_acp_flag.clone(),
                issue_id: issue.id.clone(),
                provider: agent.provider.clone(),
            },
        );
    }

    let _ = app.emit("ade-event", AdeStreamEvent::RunStarted { run: run.clone() });
    manager.emit_snapshot(app);
    run.run_id
}

#[allow(clippy::too_many_arguments)]
fn finalize_supervised_sub_run(
    manager: &AdeManager,
    app: &AppHandle,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    actually_resumed: bool,
    final_status: AgentRunStatus,
    final_exit_code: Option<i32>,
    changed_files: Vec<String>,
    summary: String,
    is_worker: bool,
) {
    if is_worker && final_status == AgentRunStatus::Succeeded {
        bump_session_turn_on_success(manager, issue_id, &agent.id, actually_resumed);
    }
    let ended_at_ms = now_ms();
    if let Ok(mut st) = manager.state.lock() {
        if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            r.status = final_status.clone();
            r.exit_code = final_exit_code;
            r.ended_at_ms = Some(ended_at_ms);
            r.changed_files = changed_files.clone();
            r.summary = Some(summary.clone());
            r.quota_wait = None;
            if let Some(ref mut detached) = r.remote_detached {
                detached.before_snapshot_raw = None;
            }
        }
        let _ = save_persisted(&manager.state_path, &st);
    }
    let _ = app.emit(
        "ade-event",
        AdeStreamEvent::RunFinished {
            run_id: run_id.to_string(),
            status: final_status,
            exit_code: final_exit_code,
            ended_at_ms,
            changed_files,
            summary: Some(summary),
        },
    );
    manager.emit_snapshot(app);
}

fn post_supervised_comment(
    manager: &AdeManager,
    app: &AppHandle,
    issue_id: &str,
    author_type: &str,
    author_id: &str,
    author_name: &str,
    body: String,
    run_id: Option<String>,
) {
    let now = now_ms();
    if let Ok(mut st) = manager.state.lock() {
        if let Some(issue_mut) = st.issues.iter_mut().find(|i| i.id == issue_id) {
            issue_mut.comments.push(IssueComment {
                id: format!("cmt-{}-{}", now, issue_mut.comments.len() + 1),
                author_type: author_type.into(),
                author_id: author_id.into(),
                author_name: author_name.into(),
                body,
                attachments: Vec::new(),
                run_id,
                created_at_ms: now,
            });
            issue_mut.updated_at_ms = now;
            let _ = save_persisted(&manager.state_path, &st);
        }
    }
    manager.emit_snapshot(app);
}

fn get_live_worker_session_id(
    manager: &AdeManager,
    issue_id: &str,
    worker: &AgentProfile,
) -> Option<String> {
    if !provider_supports_session_resume(&worker.provider) {
        return None;
    }
    let key = session_storage_key(issue_id, &worker.id);
    let host_key = agent_host_key(worker);
    manager.state.lock().ok().and_then(|st| {
        st.sessions.get(&key).and_then(|rec| {
            if rec.provider == worker.provider
                && rec.host_key == host_key
                && !rec.session_id.trim().is_empty()
            {
                Some(rec.session_id.clone())
            } else {
                None
            }
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn settle_supervised_loop(
    manager: &AdeManager,
    app: &AppHandle,
    active_run_id: &str,
    issue_id: &str,
    actor_name: &str,
    actor_agent_id: Option<String>,
    activity_summary: String,
    comment: Option<(&str, &str, &str, String, Option<String>)>,
    target_status: Option<IssueStatus>,
) {
    let now = now_ms();
    if let Ok(mut active) = manager.active_runs.lock() {
        active.remove(active_run_id);
    }
    if let Ok(mut st) = manager.state.lock() {
        if let Some(issue_mut) = st.issues.iter_mut().find(|i| i.id == issue_id) {
            if let Some((a_type, a_id, a_name, body, r_id)) = comment {
                issue_mut.comments.push(IssueComment {
                    id: format!("cmt-{}-{}", now, issue_mut.comments.len() + 1),
                    author_type: a_type.into(),
                    author_id: a_id.into(),
                    author_name: a_name.into(),
                    body,
                    attachments: Vec::new(),
                    run_id: r_id,
                    created_at_ms: now,
                });
            }
            let prev_status = issue_mut.status.clone();
            let transitioned = target_status
                .as_ref()
                .is_some_and(|next| next != &prev_status);
            if let Some(next_status) = target_status {
                if transitioned {
                    issue_mut.status = next_status.clone();
                }
            }
            issue_mut.activities.push(IssueActivity {
                id: format!("act-{}-{}", now, issue_mut.activities.len() + 1),
                kind: if transitioned {
                    "status_changed".into()
                } else {
                    "run_finished".into()
                },
                actor_name: actor_name.into(),
                summary: activity_summary,
                from_status: if transitioned { Some(prev_status) } else { None },
                to_status: if transitioned {
                    Some(issue_mut.status.clone())
                } else {
                    None
                },
                handoff_agent_id: actor_agent_id,
                created_at_ms: now,
            });
            issue_mut.updated_at_ms = now;
        }
        let _ = save_persisted(&manager.state_path, &st);
    }
    manager.emit_snapshot(app);
}

#[allow(clippy::too_many_arguments)]
fn execute_supervised_loop(
    manager: AdeManager,
    app: AppHandle,
    workspace: WorkspaceSnapshot,
    mut runtimes: Vec<RuntimeInfo>,
    issue: Issue,
    worker: AgentProfile,
    supervisor: AgentProfile,
    initial_run_id: String,
    trigger: String,
    prompt_note: Option<String>,
    initial_resume_session_id: Option<String>,
    fresh_session: bool,
    loop_started_at_ms: u64,
    cancel_flag: Arc<AtomicBool>,
    wake_now_flag: Arc<AtomicBool>,
    pid_slot: Arc<Mutex<Option<u32>>>,
    remote_kill_slot: Arc<Mutex<Option<(SshTargetConfig, String)>>>,
    steer_tx_slot: Arc<Mutex<Option<std::sync::mpsc::Sender<SteerPayload>>>>,
    is_acp_flag: Arc<AtomicBool>,
) {
    let project_dir = PathBuf::from(&workspace.project_root);
    let working_dir = if project_dir.is_dir() {
        project_dir
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };
    let worker_remote_ssh = active_ssh(worker.ssh.as_ref()).cloned();
    let worker_codex_cloud = active_codex_cloud(&worker).cloned();
    let supervisor_readonly = build_readonly_supervisor_profile(&supervisor);
    let supervisor_remote_ssh = active_ssh(supervisor_readonly.ssh.as_ref()).cloned();

    // Capture baseline worktree snapshot ONCE for the entire supervised loop
    let (loop_before_snapshot, loop_before_raw) = if let Some(ssh) = &worker_remote_ssh {
        let raw = capture_remote_worktree_snapshot_raw(ssh);
        let parsed = raw.as_deref().map(parse_remote_snapshot_output);
        (parsed, raw)
    } else if worker_codex_cloud.is_some() {
        (None, None)
    } else if workspace.health.has_git {
        (capture_worktree_snapshot(&workspace.project_root), None)
    } else {
        (None, None)
    };

    let remote_runs_root = manager.project_config().remote_runs_dir;
    let protected_fragments = manager.project_config().guardrails.protected_path_fragments;
    let full_prompt = build_agent_prompt(&worker, &issue, prompt_note.as_deref(), fresh_session);
    let full_images = collect_turn_image_paths(&issue, false, fresh_session);
    let initial_round_images = if initial_resume_session_id.is_some() {
        collect_turn_image_paths(&issue, true, false)
    } else {
        full_images.clone()
    };
    let mut current_run_id = initial_run_id;
    let mut worker_round: u32 = 1;
    let mut review_round: u32 = 0;
    let mut last_review_diff_hash: Option<u64> = None;
    let mut history_digest: Vec<String> = Vec::new();

    let mut next_worker_prompt = if initial_resume_session_id.is_some() {
        build_resume_prompt(&issue, prompt_note.as_deref())
    } else {
        full_prompt.clone()
    };
    let mut next_resume_sid = initial_resume_session_id;
    let mut is_first_worker_run = true;

    // Persistent warm live session (ACP or official Codex App Server) for local Worker —
    // stays alive across Verify self-fix and Supervisor ITERATE rounds (zero cold-start).
    let mut worker_acp: Option<LiveSessionClient> = None;
    let mut worker_acp_failed_connect = false;

    loop {
        if !is_first_worker_run {
            current_run_id = start_followup_supervised_run(
                &manager,
                &app,
                &current_run_id,
                &issue,
                &worker,
                &trigger,
                "worker",
                worker_round,
                next_resume_sid.clone(),
                &cancel_flag,
                &wake_now_flag,
                &pid_slot,
                &remote_kill_slot,
                &steer_tx_slot,
                &is_acp_flag,
            );
        }
        is_first_worker_run = false;

        let mut seq: u64 = 1;
        push_agent_log(
            &manager,
            &app,
            &current_run_id,
            &mut seq,
            "system",
            format!(
                "▶ [托管模式 · 第 {} 轮] 执行 Agent [{}] 处理 {} — {}（监控: {}）",
                worker_round, worker.name, issue.identifier, issue.title, supervisor.name
            ),
        );

        let mut actually_resumed = next_resume_sid.is_some();
        let mut guard_interrupted_reason: Option<String> = None;
        let worker_host_key = agent_host_key(&worker);
        let mut worker_quota_attempt: u32 = 0;
        let mut worker_status;
        let mut worker_exit;
        let mut worker_stdout;

        loop {
            let attempt_log_start_seq = seq;
            let mut used_acp = false;

            // Lazily establish persistent live session for local Worker on first round
            if worker_remote_ssh.is_none() && worker_acp.is_none() && !worker_acp_failed_connect {
                worker_acp = try_connect_local_live_session(
                    &manager,
                    &app,
                    &runtimes,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    &mut seq,
                    &working_dir,
                    next_resume_sid.as_deref(),
                    false,
                    &pid_slot,
                );
                if worker_acp.is_none() {
                    worker_acp_failed_connect = true;
                }
            }

            let round_images: &[String] = if worker_round == 1 && worker_quota_attempt == 0 {
                &initial_round_images
            } else {
                &[]
            };
            let remote_subdir = if worker_quota_attempt == 0 {
                format!("{}/{}", remote_runs_root, current_run_id)
            } else {
                format!("{}/{}-q{}", remote_runs_root, current_run_id, worker_quota_attempt)
            };
            let mut worker_quota_hint: Option<StructuredQuotaHint> = None;
            let (ws_val, we_val, wo_val) = if let Some(ssh) = &worker_remote_ssh {
                mark_run_transport(&manager, &app, &current_run_id, "cli");
                run_detached_remote_attempt(
                    &manager,
                    &app,
                    ssh,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    &remote_subdir,
                    &mut seq,
                    &next_worker_prompt,
                    round_images,
                    next_resume_sid.as_deref(),
                    loop_before_raw.clone(),
                    &cancel_flag,
                    &pid_slot,
                    &remote_kill_slot,
                )
            } else if let Some(ref mut live_client) = worker_acp {
                used_acp = true;
                if worker_round > 1 && worker_quota_attempt == 0 {
                    mark_run_transport(&manager, &app, &current_run_id, live_client.transport_key());
                    push_agent_log(
                        &manager,
                        &app,
                        &current_run_id,
                        &mut seq,
                        "system",
                        format!("⚡ 复用常驻 {} 热会话继续迭代（零冷启动）", live_client.label()),
                    );
                }
                let (effective_prompt, effective_images): (&str, &[String]) =
                    if worker_round == 1 && actually_resumed && !live_client.resumed() {
                        actually_resumed = false;
                        (&full_prompt, &full_images)
                    } else {
                        (&next_worker_prompt, round_images)
                    };
                let policy = AcpPermissionPolicy::for_workspace(
                    working_dir.clone(),
                    false,
                    protected_fragments.clone(),
                );
                let turn = run_live_session_turn_with_steering(
                    live_client,
                    &manager,
                    &app,
                    &current_run_id,
                    &mut seq,
                    effective_prompt,
                    effective_images,
                    None,
                    &policy,
                    &cancel_flag,
                    &pid_slot,
                    Some(&steer_tx_slot),
                    &is_acp_flag,
                );
                guard_interrupted_reason = turn.guard_interrupted_reason;
                worker_quota_hint = turn.quota_hint;
                (turn.status, turn.exit_code, turn.output_lines)
            } else {
                mark_run_transport(
                    &manager,
                    &app,
                    &current_run_id,
                    if active_codex_cloud(&worker).is_some() {
                        "codex_cloud"
                    } else {
                        "cli"
                    },
                );
                run_single_attempt(
                    &manager,
                    &app,
                    &runtimes,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    &mut seq,
                    &next_worker_prompt,
                    round_images,
                    next_resume_sid.as_deref(),
                    &working_dir,
                    &cancel_flag,
                    &pid_slot,
                )
            };
            worker_status = ws_val;
            worker_exit = we_val;
            worker_stdout = wo_val;

            // Quota-reset auto-resume for Worker inside supervised loop (before stale-session fallback)
            if worker_status == AgentRunStatus::Failed
                && guard_interrupted_reason.is_none()
                && !cancel_flag.load(Ordering::SeqCst)
            {
                let attempt_logs =
                    collect_run_logs_since(&manager, &current_run_id, attempt_log_start_seq);
                let now_ts = now_ms();
                let runtimes_cfg = manager.project_config().runtimes;
                let worker_quota_hint = enrich_quota_hint_for_provider(
                    &worker,
                    &runtimes,
                    &working_dir,
                    &runtimes_cfg,
                    &attempt_logs,
                    now_ts,
                    worker_quota_hint,
                    &mut |stream, text| {
                        push_agent_log(&manager, &app, &current_run_id, &mut seq, stream, text)
                    },
                );
                if let Some(det) = detect_quota_exhaustion_with_hint(
                    &attempt_logs,
                    now_ts,
                    worker_quota_attempt + 1,
                    worker_quota_hint.as_ref(),
                ) {
                    if manager.auto_resume_on_quota() {
                        if det.exceeds_max_wait {
                            push_agent_log(
                                &manager,
                                &app,
                                &current_run_id,
                                &mut seq,
                                "system",
                                format!(
                                    "⚠ 检测到长周期/周额度上限（预计等待超过 6 小时，跳过自动等待）: {}",
                                    det.reason
                                ),
                            );
                            break;
                        } else if worker_quota_attempt < QUOTA_MAX_ATTEMPTS {
                            if let Some(mut client) = worker_acp.take() {
                                client.close(&pid_slot);
                            }
                            worker_acp_failed_connect = false;
                            worker_quota_attempt += 1;
                            let qw = QuotaWaitInfo {
                                resume_at_ms: now_ts.saturating_add(det.wait_ms),
                                detected_at_ms: now_ts,
                                attempt: worker_quota_attempt,
                                max_attempts: QUOTA_MAX_ATTEMPTS,
                                reason: det.reason,
                                parsed_reset_time: det.parsed_reset_time,
                            };
                            match wait_for_quota_reset(
                                &manager,
                                &app,
                                &current_run_id,
                                &mut seq,
                                &qw,
                                &cancel_flag,
                                &wake_now_flag,
                            ) {
                                QuotaWaitOutcome::Cancelled => {
                                    worker_status = AgentRunStatus::Cancelled;
                                    worker_exit = None;
                                    break;
                                }
                                QuotaWaitOutcome::ResumeNow => {
                                    runtimes =
                                        detect_local_runtimes(&manager.project_config().runtimes);
                                    next_resume_sid = lookup_saved_session(
                                        &manager,
                                        &issue.id,
                                        &worker,
                                        &worker_host_key,
                                    );
                                    if next_resume_sid.is_some() {
                                        actually_resumed = true;
                                        next_worker_prompt = QUOTA_RESUME_PROMPT.to_string();
                                    } else {
                                        actually_resumed = false;
                                        next_worker_prompt = full_prompt.clone();
                                    }
                                    continue;
                                }
                            }
                        } else {
                            push_agent_log(
                                &manager,
                                &app,
                                &current_run_id,
                                &mut seq,
                                "system",
                                format!(
                                    "⚠ 已达最大自动续跑次数（{}/{}），停止自动等待。",
                                    worker_quota_attempt, QUOTA_MAX_ATTEMPTS
                                ),
                            );
                            break;
                        }
                    } else {
                        break;
                    }
                }
            }

            // Self-healing fallback when a resumed CLI worker session expired silently
            if !used_acp
                && actually_resumed
                && worker_status == AgentRunStatus::Failed
                && worker_exit != Some(-1)
                && !cancel_flag.load(Ordering::SeqCst)
                && worker_stdout.iter().all(|l| l.trim().is_empty())
            {
                clear_saved_session(&manager, &issue.id, &worker.id);
                actually_resumed = false;
                push_agent_log(
                    &manager,
                    &app,
                    &current_run_id,
                    &mut seq,
                    "system",
                    "↻ 旧会话已失效，自动回退为全新会话重试…".into(),
                );
                let retry_prompt = if worker_round == 1 {
                    full_prompt.clone()
                } else {
                    format!("{}\n\n{}", full_prompt, next_worker_prompt)
                };
                let retry = if let Some(ssh) = &worker_remote_ssh {
                    run_detached_remote_attempt(
                        &manager,
                        &app,
                        ssh,
                        &issue.id,
                        &worker,
                        &current_run_id,
                        &format!("{}/{}-retry", remote_runs_root, current_run_id),
                        &mut seq,
                        &retry_prompt,
                        &full_images,
                        None,
                        loop_before_raw.clone(),
                        &cancel_flag,
                        &pid_slot,
                        &remote_kill_slot,
                    )
                } else {
                    run_single_attempt(
                        &manager,
                        &app,
                        &runtimes,
                        &issue.id,
                        &worker,
                        &current_run_id,
                        &mut seq,
                        &retry_prompt,
                        &full_images,
                        None,
                        &working_dir,
                        &cancel_flag,
                        &pid_slot,
                    )
                };
                worker_status = retry.0;
                worker_exit = retry.1;
                worker_stdout = retry.2;
            }
            break;
        }

        let changed_files = if let Some(ssh) = &worker_remote_ssh {
            match (&loop_before_snapshot, capture_remote_worktree_snapshot(ssh)) {
                (Some(before), Some(after)) => diff_remote_worktree_snapshots(ssh, before, &after),
                _ => Vec::new(),
            }
        } else if workspace.health.has_git {
            match (&loop_before_snapshot, capture_worktree_snapshot(&workspace.project_root)) {
                (Some(before), Some(after)) => {
                    diff_worktree_snapshots(&workspace.project_root, before, &after)
                }
                _ => Vec::new(),
            }
        } else {
            Vec::new()
        };

        let worker_summary =
            summarize_agent_output(&worker_stdout, &worker_status, &changed_files);

        // Guard check immediately after worker finishes
        match check_supervision_guard(
            &manager,
            &issue.id,
            &supervisor.id,
            loop_started_at_ms,
            &cancel_flag,
        ) {
            SupervisionGuard::Cancelled => {
                finalize_supervised_sub_run(
                    &manager,
                    &app,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    actually_resumed,
                    AgentRunStatus::Cancelled,
                    worker_exit,
                    changed_files,
                    worker_summary.clone(),
                    true,
                );
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &worker.name,
                    Some(worker.id.clone()),
                    "托管运行已被用户停止".into(),
                    None,
                    None,
                );
                return;
            }
            SupervisionGuard::HumanSwitchedToManual => {
                finalize_supervised_sub_run(
                    &manager,
                    &app,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    actually_resumed,
                    worker_status,
                    worker_exit,
                    changed_files,
                    worker_summary.clone(),
                    true,
                );
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    "Developer",
                    None,
                    "监控者已切换为人工，自动闭环结束并交还人工".into(),
                    Some((
                        "agent",
                        &worker.id,
                        &worker.name,
                        worker_summary,
                        Some(current_run_id.clone()),
                    )),
                    None,
                );
                return;
            }
            SupervisionGuard::HumanCommented => {
                finalize_supervised_sub_run(
                    &manager,
                    &app,
                    &issue.id,
                    &worker,
                    &current_run_id,
                    actually_resumed,
                    worker_status,
                    worker_exit,
                    changed_files,
                    worker_summary.clone(),
                    true,
                );
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    "Developer",
                    None,
                    "检测到人工评论介入，暂停自动监控并交还人工".into(),
                    Some((
                        "agent",
                        &worker.id,
                        &worker.name,
                        worker_summary,
                        Some(current_run_id.clone()),
                    )),
                    None,
                );
                return;
            }
            SupervisionGuard::Continue => {}
        }

        // If worker crashed or was interrupted by ACP live guard, stop immediately without waking Supervisor (0 supervisor tokens burned)
        if worker_status != AgentRunStatus::Succeeded {
            finalize_supervised_sub_run(
                &manager,
                &app,
                &issue.id,
                &worker,
                &current_run_id,
                actually_resumed,
                worker_status,
                worker_exit,
                changed_files,
                worker_summary.clone(),
                true,
            );
            let (act_msg, cmt_body) = if let Some(ref reason) = guard_interrupted_reason {
                (
                    format!(
                        "第 {} 轮触发 ACP 实时护栏熔断（{}），已移至 Blocked",
                        worker_round,
                        truncate_chars(reason, 80)
                    ),
                    format!(
                        "**[ACP 实时护栏熔断 · 跳过监控验收]**\n\n执行 Agent `{}` 在第 {} 轮触发实时安全/异常守卫并已通过 `session/cancel` 优雅中断，未消耗监控 Token。\n\n- **触发原因**：{}\n\n{}",
                        worker.name, worker_round, reason, worker_summary
                    ),
                )
            } else {
                (
                    format!("第 {} 轮执行失败，未唤醒监控 Agent，已移至 Blocked", worker_round),
                    format!(
                        "**[执行异常 · 跳过监控验收]**\n\n执行 Agent `{}` 在第 {} 轮异常退出（exit {:?}），为节省监控 Token 已直接转入 `Blocked` 等待人工排查。\n\n{}",
                        worker.name, worker_round, worker_exit, worker_summary
                    ),
                )
            };
            settle_supervised_loop(
                &manager,
                &app,
                &current_run_id,
                &issue.id,
                &worker.name,
                Some(worker.id.clone()),
                act_msg,
                Some((
                    "system",
                    "supervisor-harness",
                    "ADE 监控熔断",
                    cmt_body,
                    Some(current_run_id.clone()),
                )),
                Some(IssueStatus::Blocked),
            );
            return;
        }

        // Finalize this worker sub-run before launching Supervisor review
        finalize_supervised_sub_run(
            &manager,
            &app,
            &issue.id,
            &worker,
            &current_run_id,
            actually_resumed,
            worker_status,
            worker_exit,
            changed_files.clone(),
            worker_summary.clone(),
            true,
        );

        // Re-check guard before waking Supervisor
        if check_supervision_guard(
            &manager,
            &issue.id,
            &supervisor.id,
            loop_started_at_ms,
            &cancel_flag,
        ) != SupervisionGuard::Continue
        {
            settle_supervised_loop(
                &manager,
                &app,
                &current_run_id,
                &issue.id,
                "Developer",
                None,
                "验收阶段收到停止/人工接管信号，已结束监控循环".into(),
                None,
                None,
            );
            return;
        }

        // ---------- Stage B: Build Fixed-Budget Evidence Packet ----------
        review_round += 1;
        let evidence = collect_evidence_diff(
            &workspace,
            worker_remote_ssh.as_ref(),
            &changed_files,
        );

        // Circuit breaker: if a review iteration made zero diff progress on code edits, trip before paying Supervisor again
        if review_round > 1
            && !changed_files.is_empty()
            && last_review_diff_hash == Some(evidence.diff_hash)
        {
            settle_supervised_loop(
                &manager,
                &app,
                &current_run_id,
                &issue.id,
                &supervisor.name,
                Some(supervisor.id.clone()),
                "打回修改后工作区 Diff 无变化，触发熔断并移至 Blocked".into(),
                Some((
                    "system",
                    "supervisor-harness",
                    "ADE 监控熔断",
                    format!(
                        "**[原地打转熔断 · 跳过重复评审]**\n\n执行 Agent `{}` 在打回后产出的工作区 Diff 与上一轮完全一致，已直接停表并移至 `Blocked` 等待人工介入。",
                        worker.name
                    ),
                    Some(current_run_id.clone()),
                )),
                Some(IssueStatus::Blocked),
            );
            return;
        }
        last_review_diff_hash = Some(evidence.diff_hash);

        let supervisor_prompt = build_supervisor_evidence_prompt(
            &issue,
            &worker,
            &changed_files,
            &evidence,
            &worker_summary,
            &history_digest,
            review_round,
        );

        // ---------- Stage C: Stateless Read-Only Supervisor Review ----------
        current_run_id = start_followup_supervised_run(
            &manager,
            &app,
            &current_run_id,
            &issue,
            &supervisor,
            "supervisor_review",
            "supervisor",
            review_round,
            None, // Strictly stateless!
            &cancel_flag,
            &wake_now_flag,
            &pid_slot,
            &remote_kill_slot,
            &steer_tx_slot,
            &is_acp_flag,
        );

        let mut sup_seq: u64 = 1;
        push_agent_log(
            &manager,
            &app,
            &current_run_id,
            &mut sup_seq,
            "system",
            format!(
                "▶ [只读监控验收 · 第 {}/{} 轮] Agent [{}] 正在审阅 {} 的候选交付包（{} 个变更文件）",
                review_round,
                MAX_SUPERVISED_REVIEW_ITERATIONS,
                supervisor.name,
                issue.identifier,
                changed_files.len()
            ),
        );

        let mut sup_quota_attempt: u32 = 0;
        let mut sup_status;
        let mut sup_exit;
        let mut sup_stdout;
        loop {
            let attempt_log_start_seq = sup_seq;
            let mut sup_guard_reason: Option<String> = None;
            let mut sup_quota_hint: Option<StructuredQuotaHint> = None;
            let remote_subdir = if sup_quota_attempt == 0 {
                format!("{}/{}", remote_runs_root, current_run_id)
            } else {
                format!("{}/{}-q{}", remote_runs_root, current_run_id, sup_quota_attempt)
            };
            let (ss, se, so) = if let Some(ssh) = &supervisor_remote_ssh {
                mark_run_transport(&manager, &app, &current_run_id, "cli");
                run_detached_remote_attempt(
                    &manager,
                    &app,
                    ssh,
                    &issue.id,
                    &supervisor_readonly,
                    &current_run_id,
                    &remote_subdir,
                    &mut sup_seq,
                    &supervisor_prompt,
                    &full_images,
                    None,
                    None,
                    &cancel_flag,
                    &pid_slot,
                    &remote_kill_slot,
                )
            } else if let Some(mut sup_live) = try_connect_local_live_session(
                &manager,
                &app,
                &runtimes,
                &issue.id,
                &supervisor_readonly,
                &current_run_id,
                &mut sup_seq,
                &working_dir,
                None, // Strictly stateless!
                true, // Hard read-only mode enforced by Sandbox + PermissionGuard!
                &pid_slot,
            ) {
                let policy = AcpPermissionPolicy::for_workspace(
                    working_dir.clone(),
                    true,
                    protected_fragments.clone(),
                );
                let verdict_schema = supervisor_verdict_output_schema();
                let turn = run_live_session_turn_with_steering(
                    &mut sup_live,
                    &manager,
                    &app,
                    &current_run_id,
                    &mut sup_seq,
                    &supervisor_prompt,
                    &full_images,
                    Some(&verdict_schema),
                    &policy,
                    &cancel_flag,
                    &pid_slot,
                    None, // Supervisor review is non-interactive
                    &is_acp_flag,
                );
                sup_guard_reason = turn.guard_interrupted_reason;
                sup_quota_hint = turn.quota_hint;
                sup_live.close(&pid_slot);
                (turn.status, turn.exit_code, turn.output_lines)
            } else {
                mark_run_transport(
                    &manager,
                    &app,
                    &current_run_id,
                    if active_codex_cloud(&supervisor_readonly).is_some() {
                        "codex_cloud"
                    } else {
                        "cli"
                    },
                );
                run_single_attempt(
                    &manager,
                    &app,
                    &runtimes,
                    &issue.id,
                    &supervisor_readonly,
                    &current_run_id,
                    &mut sup_seq,
                    &supervisor_prompt,
                    &full_images,
                    None,
                    &working_dir,
                    &cancel_flag,
                    &pid_slot,
                )
            };
            sup_status = ss;
            sup_exit = se;
            sup_stdout = so;

            if sup_status == AgentRunStatus::Failed
                && sup_guard_reason.is_none()
                && !cancel_flag.load(Ordering::SeqCst)
                && manager.auto_resume_on_quota()
            {
                let attempt_logs =
                    collect_run_logs_since(&manager, &current_run_id, attempt_log_start_seq);
                let now_ts = now_ms();
                let runtimes_cfg = manager.project_config().runtimes;
                let sup_quota_hint = enrich_quota_hint_for_provider(
                    &supervisor_readonly,
                    &runtimes,
                    &working_dir,
                    &runtimes_cfg,
                    &attempt_logs,
                    now_ts,
                    sup_quota_hint,
                    &mut |stream, text| {
                        push_agent_log(&manager, &app, &current_run_id, &mut sup_seq, stream, text)
                    },
                );
                if let Some(det) = detect_quota_exhaustion_with_hint(
                    &attempt_logs,
                    now_ts,
                    sup_quota_attempt + 1,
                    sup_quota_hint.as_ref(),
                ) {
                    if det.exceeds_max_wait {
                        push_agent_log(
                            &manager,
                            &app,
                            &current_run_id,
                            &mut sup_seq,
                            "system",
                            format!(
                                "⚠ 监控 Agent 检测到长周期/周额度上限（预计等待超过 6 小时，跳过自动等待）: {}",
                                det.reason
                            ),
                        );
                        break;
                    } else if sup_quota_attempt < QUOTA_MAX_ATTEMPTS {
                        sup_quota_attempt += 1;
                        let qw = QuotaWaitInfo {
                            resume_at_ms: now_ts.saturating_add(det.wait_ms),
                            detected_at_ms: now_ts,
                            attempt: sup_quota_attempt,
                            max_attempts: QUOTA_MAX_ATTEMPTS,
                            reason: det.reason,
                            parsed_reset_time: det.parsed_reset_time,
                        };
                        match wait_for_quota_reset(
                            &manager,
                            &app,
                            &current_run_id,
                            &mut sup_seq,
                            &qw,
                            &cancel_flag,
                            &wake_now_flag,
                        ) {
                            QuotaWaitOutcome::Cancelled => {
                                sup_status = AgentRunStatus::Cancelled;
                                sup_exit = None;
                                break;
                            }
                            QuotaWaitOutcome::ResumeNow => {
                                runtimes = detect_local_runtimes(&manager.project_config().runtimes);
                                continue;
                            }
                        }
                    } else {
                        push_agent_log(
                            &manager,
                            &app,
                            &current_run_id,
                            &mut sup_seq,
                            "system",
                            format!(
                                "⚠ 监控 Agent 已达最大自动续跑次数（{}/{}），停止自动等待。",
                                sup_quota_attempt, QUOTA_MAX_ATTEMPTS
                            ),
                        );
                    }
                }
            }
            break;
        }

        let sup_raw_summary = summarize_agent_output(&sup_stdout, &sup_status, &[]);
        finalize_supervised_sub_run(
            &manager,
            &app,
            &issue.id,
            &supervisor,
            &current_run_id,
            false,
            sup_status.clone(),
            sup_exit,
            Vec::new(),
            sup_raw_summary.clone(),
            false,
        );

        // Check guard after supervisor finishes
        match check_supervision_guard(
            &manager,
            &issue.id,
            &supervisor.id,
            loop_started_at_ms,
            &cancel_flag,
        ) {
            SupervisionGuard::Cancelled => {
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &supervisor.name,
                    Some(supervisor.id.clone()),
                    "监控验收已被用户停止".into(),
                    None,
                    None,
                );
                return;
            }
            SupervisionGuard::HumanSwitchedToManual | SupervisionGuard::HumanCommented => {
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    "Developer",
                    None,
                    "人工已接管监控，自动闭环结束".into(),
                    None,
                    None,
                );
                return;
            }
            SupervisionGuard::Continue => {}
        }

        if sup_status != AgentRunStatus::Succeeded {
            settle_supervised_loop(
                &manager,
                &app,
                &current_run_id,
                &issue.id,
                &supervisor.name,
                Some(supervisor.id.clone()),
                "监控 Agent 进程异常退出，已移至 Blocked 等待人工处理".into(),
                Some((
                    "system",
                    "supervisor-harness",
                    "ADE 监控异常",
                    format!(
                        "**[监控 Agent 运行异常]**\n\n监控 Agent `{}` 执行失败（exit {:?}），Issue 已切至 `Blocked` 等待人工审阅。\n\n执行 Agent 摘要：\n{}",
                        supervisor.name, sup_exit, worker_summary
                    ),
                    Some(current_run_id.clone()),
                )),
                Some(IssueStatus::Blocked),
            );
            return;
        }

        let verdict = match parse_supervisor_verdict(&sup_stdout) {
            Ok(v) => v,
            Err(err) => {
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &supervisor.name,
                    Some(supervisor.id.clone()),
                    "监控裁决解析失败，已移至 Blocked 等待人工审阅".into(),
                    Some((
                        "agent",
                        &supervisor.id,
                        &supervisor.name,
                        format!(
                            "**[监控输出未按 JSON 裁决格式返回 · 已转人工]**\n\n解析原因：{}\n\n原始输出摘要：\n{}",
                            err, sup_raw_summary
                        ),
                        Some(current_run_id.clone()),
                    )),
                    Some(IssueStatus::Blocked),
                );
                return;
            }
        };

        match verdict.verdict {
            SupervisorDecision::Pass => {
                let target_status = if worker.auto_move_to_review {
                    Some(IssueStatus::InReview)
                } else {
                    None
                };
                let comment_body = format!(
                    "**[验收通过 · PASS]**（第 {} 轮 · {} 个变更文件）\n\n{}",
                    review_round,
                    changed_files.len(),
                    verdict.summary
                );
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &supervisor.name,
                    Some(supervisor.id.clone()),
                    if target_status.is_some() {
                        format!(
                            "监控 Agent [{}] 验收通过（第 {} 轮），自动移至 In Review",
                            supervisor.name, review_round
                        )
                    } else {
                        format!(
                            "监控 Agent [{}] 验收通过（第 {} 轮）",
                            supervisor.name, review_round
                        )
                    },
                    Some((
                        "agent",
                        &supervisor.id,
                        &supervisor.name,
                        comment_body,
                        Some(current_run_id.clone()),
                    )),
                    target_status,
                );
                return;
            }
            SupervisorDecision::Iterate => {
                let fb = verdict
                    .feedback
                    .clone()
                    .unwrap_or_else(|| verdict.summary.clone());
                history_digest.push(format!(
                    "- 第 {} 轮 ITERATE: {}",
                    review_round,
                    truncate_chars(&verdict.summary, 180)
                ));

                if review_round >= MAX_SUPERVISED_REVIEW_ITERATIONS {
                    settle_supervised_loop(
                        &manager,
                        &app,
                        &current_run_id,
                        &issue.id,
                        &supervisor.name,
                        Some(supervisor.id.clone()),
                        format!(
                            "已达最大监控打回上限 ({} 轮)，触发熔断并移至 Blocked",
                            MAX_SUPERVISED_REVIEW_ITERATIONS
                        ),
                        Some((
                            "agent",
                            &supervisor.id,
                            &supervisor.name,
                            format!(
                                "**[已达最大打回上限 ({} 轮) · 转入人工]**\n\n结论：{}\n\n剩余修改意见：\n{}",
                                MAX_SUPERVISED_REVIEW_ITERATIONS, verdict.summary, fb
                            ),
                            Some(current_run_id.clone()),
                        )),
                        Some(IssueStatus::Blocked),
                    );
                    return;
                }

                // Post intermediate review comment so the human can follow the loop in real time
                post_supervised_comment(
                    &manager,
                    &app,
                    &issue.id,
                    "agent",
                    &supervisor.id,
                    &supervisor.name,
                    format!(
                        "**[打回修改 · 第 {} 轮]**\n\n{}\n\n**修改清单：**\n{}",
                        review_round, verdict.summary, fb
                    ),
                    Some(current_run_id.clone()),
                );

                worker_round += 1;
                next_resume_sid = get_live_worker_session_id(&manager, &issue.id, &worker);
                next_worker_prompt = if worker_acp.is_some() || next_resume_sid.is_some() {
                    build_supervisor_iterate_prompt(&issue, &supervisor.name, review_round, &fb)
                } else {
                    format!(
                        "{}\n\n{}",
                        full_prompt,
                        build_supervisor_iterate_prompt(&issue, &supervisor.name, review_round, &fb)
                    )
                };
            }
            SupervisorDecision::Takeover => {
                let fb_section = verdict
                    .feedback
                    .as_deref()
                    .map(|f| format!("\n\n**交接线索：**\n{}", f))
                    .unwrap_or_default();
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &supervisor.name,
                    Some(supervisor.id.clone()),
                    format!(
                        "监控 Agent [{}] 建议由强模型接管，已移至 Blocked",
                        supervisor.name
                    ),
                    Some((
                        "agent",
                        &supervisor.id,
                        &supervisor.name,
                        format!(
                            "**[建议强模型接管 · TAKEOVER]**\n\n{}{}",
                            verdict.summary, fb_section
                        ),
                        Some(current_run_id.clone()),
                    )),
                    Some(IssueStatus::Blocked),
                );
                return;
            }
            SupervisorDecision::Escalate => {
                let q_block = if verdict.questions.is_empty() {
                    String::new()
                } else {
                    let list = verdict
                        .questions
                        .iter()
                        .enumerate()
                        .map(|(i, q)| format!("{}. {}", i + 1, q))
                        .collect::<Vec<_>>()
                        .join("\n");
                    format!("\n\n**待确认问题：**\n{}", list)
                };
                settle_supervised_loop(
                    &manager,
                    &app,
                    &current_run_id,
                    &issue.id,
                    &supervisor.name,
                    Some(supervisor.id.clone()),
                    format!(
                        "监控 Agent [{}] 请求人工决策，已移至 Blocked",
                        supervisor.name
                    ),
                    Some((
                        "agent",
                        &supervisor.id,
                        &supervisor.name,
                        format!(
                            "**[需要人工决策 · ESCALATE]**\n\n{}{}",
                            verdict.summary, q_block
                        ),
                        Some(current_run_id.clone()),
                    )),
                    Some(IssueStatus::Blocked),
                );
                return;
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn run_single_attempt(
    manager: &AdeManager,
    app: &AppHandle,
    runtimes: &[RuntimeInfo],
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    seq: &mut u64,
    prompt: &str,
    image_paths: &[String],
    resume_session_id: Option<&str>,
    working_dir: &Path,
    cancel_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
) -> (AgentRunStatus, Option<i32>, Vec<String>) {
    let effective_prompt = if agent.provider == AgentProvider::Codex {
        prompt.to_string()
    } else {
        append_image_paths_to_prompt(prompt, image_paths)
    };
    let cli_images: &[String] = if agent.provider == AgentProvider::Codex {
        image_paths
    } else {
        &[]
    };
    let runtimes_cfg = manager.project_config().runtimes;
    match build_provider_command(
        agent,
        runtimes,
        &runtimes_cfg,
        &effective_prompt,
        cli_images,
        resume_session_id,
    ) {
        Err(err_msg) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "stderr",
                format!("✗ 无法启动运行时: {}", err_msg),
            );
            (AgentRunStatus::Failed, Some(-1), Vec::new())
        }
        Ok(spec) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                format!("$ {}", spec.preview),
            );
            run_agent_process(
                manager,
                app,
                issue_id,
                agent,
                run_id,
                seq,
                &spec,
                working_dir,
                cancel_flag,
                pid_slot,
            )
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StreamProtocol {
    PlainText,
    ClaudeCursorStreamJson,
    CodexJsonl,
    GeminiStreamJson,
    AntigravityStreamJson,
}

impl StreamProtocol {
    fn as_str(self) -> &'static str {
        match self {
            StreamProtocol::PlainText => "plain",
            StreamProtocol::ClaudeCursorStreamJson => "claude_cursor",
            StreamProtocol::CodexJsonl => "codex",
            StreamProtocol::GeminiStreamJson => "gemini",
            StreamProtocol::AntigravityStreamJson => "antigravity",
        }
    }

    fn from_str(s: &str) -> Self {
        match s {
            "claude_cursor" => StreamProtocol::ClaudeCursorStreamJson,
            "codex" => StreamProtocol::CodexJsonl,
            "gemini" => StreamProtocol::GeminiStreamJson,
            "antigravity" => StreamProtocol::AntigravityStreamJson,
            _ => StreamProtocol::PlainText,
        }
    }
}

struct ProviderCommandSpec {
    program: String,
    args: Vec<String>,
    stdin_payload: Option<String>,
    preview: String,
    stream_protocol: StreamProtocol,
}

fn has_any_flag(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|arg| {
        flags
            .iter()
            .any(|f| arg == f || arg.starts_with(&format!("{}=", f)))
    })
}

fn is_cursor_readonly_extra(extra: &[String]) -> bool {
    let mut iter = extra.iter();
    while let Some(arg) = iter.next() {
        if arg == "--plan" || arg == "--mode=plan" || arg == "--mode=ask" {
            return true;
        }
        if arg == "--mode" {
            if let Some(val) = iter.next() {
                if val == "plan" || val == "ask" {
                    return true;
                }
            }
        }
    }
    false
}

/// Shared headless CLI argument builder for both local and SSH remote executions.
/// Pulls headless auto-approval, structured JSONL streaming, and session-resume flags downwards
/// so autonomous ADE runs never stall and automatically capture CLI session IDs, while honoring
/// explicit user overrides in `extra_args`.
fn build_standard_provider_args(
    agent: &AgentProfile,
    extra: Vec<String>,
    resume_session_id: Option<&str>,
    image_paths: &[String],
) -> (Vec<String>, String, StreamProtocol) {
    let resume_id = resume_session_id.map(|s| s.trim()).filter(|s| !s.is_empty());
    let user_set_output = has_any_flag(&extra, &["--output-format", "-o", "--json"]);
    let user_set_resume = has_any_flag(&extra, &["--resume", "-r"]);

    match agent.provider {
        AgentProvider::Cursor => {
            let mut args = vec!["--print".to_string()];
            if !is_cursor_readonly_extra(&extra)
                && !has_any_flag(&extra, &["--force", "-f", "--yolo", "--auto-review"])
            {
                args.push("--force".to_string());
            }
            if !has_any_flag(&extra, &["--trust"]) {
                args.push("--trust".to_string());
            }
            if !has_any_flag(&extra, &["--approve-mcps"]) {
                args.push("--approve-mcps".to_string());
            }
            let protocol = if !user_set_output {
                args.push("--output-format".to_string());
                args.push("stream-json".to_string());
                StreamProtocol::ClaudeCursorStreamJson
            } else {
                StreamProtocol::PlainText
            };
            let mut resume_label = String::new();
            if let Some(sid) = resume_id {
                if !user_set_resume {
                    args.push("--resume".to_string());
                    args.push(sid.to_string());
                    resume_label = format!(" --resume {}", short_session_preview(sid));
                }
            }
            if !agent.model.is_empty() {
                args.push("--model".to_string());
                args.push(agent.model.clone());
            }
            let force_label = if args.iter().any(|a| a == "--force") {
                " --force"
            } else {
                ""
            };
            let fmt_label = if protocol == StreamProtocol::ClaudeCursorStreamJson {
                " --output-format stream-json"
            } else {
                ""
            };
            args.extend(extra);
            let preview = format!(
                "cursor-agent --print{} --trust{}{}{}",
                force_label,
                fmt_label,
                resume_label,
                model_preview(&agent.model)
            );
            (args, preview, protocol)
        }
        AgentProvider::Codex => {
            if let Some(cloud) = active_codex_cloud(agent) {
                // Official OpenAI Codex Cloud (`codex exec --cloud` / `codex exec --cloud resume <uuid>`).
                // Cloud container manages permissions itself; strip incompatible local flags and omit
                // `--env` / `-m` on resume (enforced by Codex 0.175+ CLI).
                let options = crate::codex_app_server::CodexTurnOptions::parse(&extra);
                let cloud_extra = strip_cloud_incompatible_flags(&extra);
                let resolved_env_id =
                    crate::codex_app_server::resolve_codex_cloud_env_id(&cloud.env_id);
                let explicit_env_id =
                    (!resolved_env_id.is_empty() && resolved_env_id != "asenvcfg_base")
                        .then_some(resolved_env_id);
                let mut args = vec!["exec".to_string(), "--cloud".to_string()];
                let is_resuming = resume_id.is_some() && !user_set_resume;
                if is_resuming {
                    args.push("resume".to_string());
                } else if let Some(ref eid) = explicit_env_id {
                    args.push("--env".to_string());
                    args.push(eid.clone());
                }
                let protocol = if !user_set_output {
                    args.push("--json".to_string());
                    StreamProtocol::CodexJsonl
                } else {
                    StreamProtocol::PlainText
                };
                if !is_resuming && !agent.model.is_empty() {
                    args.push("-m".to_string());
                    args.push(agent.model.clone());
                }
                // --cloud rejects -c overrides and --service-tier even on a new thread.
                let effort_label = if let Some(effort) = options.effort {
                    args.extend(["--effort".to_string(), effort.clone()]);
                    format!(" --effort {}", effort)
                } else {
                    String::new()
                };
                for img in image_paths {
                    if !img.trim().is_empty() {
                        args.push("-i".to_string());
                        args.push(img.clone());
                    }
                }
                args.extend(cloud_extra);
                let mut resume_label = String::new();
                if let Some(sid) = resume_id {
                    if is_resuming {
                        args.push(sid.to_string());
                        resume_label = format!(" resume {}", short_session_preview(sid));
                    }
                }
                args.push("-".to_string());
                let env_label = if !is_resuming {
                    if let Some(ref eid) = explicit_env_id {
                        let short = if eid.len() > 28 {
                            format!("…{}", &eid[eid.len() - 18..])
                        } else {
                            eid.clone()
                        };
                        format!(" --env {}", short)
                    } else {
                        String::new()
                    }
                } else {
                    String::new()
                };
                let json_label = if protocol == StreamProtocol::CodexJsonl {
                    " --json"
                } else {
                    ""
                };
                let m_label = if is_resuming {
                    String::new()
                } else {
                    model_preview(&agent.model)
                };
                let speed_note = if options.service_tier.is_some() {
                    "（Cloud CLI 不支持指定速度，沿用云端设置）"
                } else {
                    ""
                };
                let preview = format!(
                    "codex exec --cloud{resume_label}{env_label}{json_label}{m_label}{effort_label} -{speed_note}"
                );
                (args, preview, protocol)
            } else {
                // Official OpenAI `codex exec` fallback / non-interactive CLI mode:
                // uses recommended `--sandbox workspace-write` on new turns (never deprecated `--full-auto`),
                // `--json` structured JSONL output, and `exec resume <threadId>` session continuity.
                let mut args = vec!["exec".to_string()];
                let is_resuming = resume_id.is_some() && !user_set_resume;
                if is_resuming {
                    args.push("resume".to_string());
                }
                let has_sandbox_or_approval = has_any_flag(
                    &extra,
                    &[
                        "--sandbox",
                        "-s",
                        "--approve-for-me",
                        "--dangerously-bypass-approvals-and-sandbox",
                    ],
                );
                if !is_resuming && !has_sandbox_or_approval {
                    args.push("--sandbox".to_string());
                    args.push("workspace-write".to_string());
                }
                let protocol = if !user_set_output {
                    args.push("--json".to_string());
                    StreamProtocol::CodexJsonl
                } else {
                    StreamProtocol::PlainText
                };
                if !agent.model.is_empty() {
                    args.push("-m".to_string());
                    args.push(agent.model.clone());
                }
                for img in image_paths {
                    if !img.trim().is_empty() {
                        args.push("-i".to_string());
                        args.push(img.clone());
                    }
                }
                args.push("--skip-git-repo-check".to_string());
                args.extend(extra);
                let mut resume_label = String::new();
                if let Some(sid) = resume_id {
                    if is_resuming {
                        args.push(sid.to_string());
                        resume_label = format!(" resume {}", short_session_preview(sid));
                    }
                }
                args.push("-".to_string());
                let sandbox_label = if !is_resuming && !has_sandbox_or_approval {
                    " --sandbox workspace-write"
                } else {
                    ""
                };
                let json_label = if protocol == StreamProtocol::CodexJsonl {
                    " --json"
                } else {
                    ""
                };
                let preview = format!(
                    "codex exec{}{}{}{} --skip-git-repo-check -",
                    resume_label,
                    sandbox_label,
                    json_label,
                    model_preview(&agent.model)
                );
                (args, preview, protocol)
            }
        }
        AgentProvider::Gemini => {
            let mut args = Vec::new();
            if !has_any_flag(&extra, &["--approval-mode"]) {
                args.push("--approval-mode".to_string());
                args.push("yolo".to_string());
            }
            let protocol = if !user_set_output {
                args.push("-o".to_string());
                args.push("stream-json".to_string());
                StreamProtocol::GeminiStreamJson
            } else {
                StreamProtocol::PlainText
            };
            let mut resume_label = String::new();
            if let Some(sid) = resume_id {
                if !user_set_resume {
                    args.push("-r".to_string());
                    args.push(sid.to_string());
                    resume_label = format!(" -r {}", short_session_preview(sid));
                }
            }
            args.push("-p".to_string());
            args.push(String::new());
            if !agent.model.is_empty() {
                args.push("-m".to_string());
                args.push(agent.model.clone());
            }
            args.extend(extra);
            let fmt_label = if protocol == StreamProtocol::GeminiStreamJson {
                " -o stream-json"
            } else {
                ""
            };
            let preview = format!(
                "gemini --approval-mode yolo{}{} -p <stdin>{}",
                fmt_label,
                resume_label,
                model_preview(&agent.model)
            );
            (args, preview, protocol)
        }
        AgentProvider::Claude | AgentProvider::Codebuddy => {
            let mut args = vec!["-p".to_string()];
            let protocol = if !user_set_output {
                args.push("--output-format".to_string());
                args.push("stream-json".to_string());
                if !has_any_flag(&extra, &["--verbose"]) {
                    args.push("--verbose".to_string());
                }
                StreamProtocol::ClaudeCursorStreamJson
            } else {
                StreamProtocol::PlainText
            };
            let skip_perms = !has_any_flag(
                &extra,
                &["--dangerously-skip-permissions", "--permission-mode", "-y"],
            );
            if skip_perms {
                args.push("--dangerously-skip-permissions".to_string());
            }
            let mut resume_label = String::new();
            if let Some(sid) = resume_id {
                if !user_set_resume {
                    args.push("--resume".to_string());
                    args.push(sid.to_string());
                    resume_label = format!(" --resume {}", short_session_preview(sid));
                }
            }
            if !agent.model.is_empty() {
                args.push("--model".to_string());
                args.push(agent.model.clone());
            }
            args.extend(extra);
            let label = match agent.provider {
                AgentProvider::Codebuddy => "codebuddy",
                _ => "claude",
            };
            let perm_label = if skip_perms {
                " --dangerously-skip-permissions"
            } else {
                ""
            };
            let fmt_label = if protocol == StreamProtocol::ClaudeCursorStreamJson {
                " --output-format stream-json --verbose"
            } else {
                ""
            };
            let preview = format!(
                "{} -p{}{}{}{}",
                label,
                fmt_label,
                perm_label,
                resume_label,
                model_preview(&agent.model)
            );
            (args, preview, protocol)
        }
        AgentProvider::Antigravity => {
            let mut args = vec!["-p".to_string()];
            let protocol = if !user_set_output {
                args.push("--output-format".to_string());
                args.push("stream-json".to_string());
                StreamProtocol::AntigravityStreamJson
            } else {
                StreamProtocol::PlainText
            };
            let skip_perms = !has_any_flag(
                &extra,
                &["--dangerously-skip-permissions", "--mode", "--sandbox"],
            );
            if skip_perms {
                args.push("--dangerously-skip-permissions".to_string());
            }
            let mut resume_label = String::new();
            let user_set_agy_resume =
                user_set_resume || has_any_flag(&extra, &["--conversation", "--continue", "-c"]);
            if let Some(sid) = resume_id {
                if !user_set_agy_resume {
                    args.push("--conversation".to_string());
                    args.push(sid.to_string());
                    resume_label = format!(" --conversation {}", short_session_preview(sid));
                }
            }
            if !agent.model.is_empty() {
                args.push("--model".to_string());
                args.push(agent.model.clone());
            }
            args.extend(extra);
            let perm_label = if skip_perms {
                " --dangerously-skip-permissions"
            } else {
                ""
            };
            let fmt_label = if protocol == StreamProtocol::AntigravityStreamJson {
                " --output-format stream-json"
            } else {
                ""
            };
            let preview = format!(
                "agy -p{}{}{}{}",
                fmt_label,
                perm_label,
                resume_label,
                model_preview(&agent.model)
            );
            (args, preview, protocol)
        }
        AgentProvider::Opencode => {
            let mut args = vec!["run".to_string()];
            if !agent.model.is_empty() {
                args.push("--model".to_string());
                args.push(agent.model.clone());
            }
            args.extend(extra);
            let preview = format!("opencode run{}", model_preview(&agent.model));
            (args, preview, StreamProtocol::PlainText)
        }
        AgentProvider::Custom => unreachable!(),
    }
}

fn short_session_preview(sid: &str) -> String {
    if sid.chars().count() > 12 {
        format!("{}…", sid.chars().take(12).collect::<String>())
    } else {
        sid.to_string()
    }
}

fn build_provider_command(
    agent: &AgentProfile,
    runtimes: &[RuntimeInfo],
    runtimes_cfg: &RuntimeOverridesConfig,
    prompt: &str,
    image_paths: &[String],
    resume_session_id: Option<&str>,
) -> Result<ProviderCommandSpec, String> {
    if let Some(ssh) = active_ssh(agent.ssh.as_ref()) {
        return build_ssh_provider_command(
            agent,
            ssh,
            prompt,
            resume_session_id,
            image_paths,
            runtimes_cfg,
        );
    }

    let extra = split_shell_args(&agent.extra_args);

    if agent.provider == AgentProvider::Custom {
        let custom = agent.custom_command.trim();
        if custom.is_empty() {
            return Err("自定义 Agent 未配置 CLI 命令路径".into());
        }
        let parts = split_shell_args(custom);
        let Some((first, rest)) = parts.split_first() else {
            return Err("自定义 Agent 命令为空".into());
        };
        let mut args: Vec<String> = rest.to_vec();
        args.extend(extra);
        let (program, full_args) = wrap_windows_executable(first, args);
        return Ok(ProviderCommandSpec {
            preview: format!("{} (stdin prompt)", custom),
            program,
            args: full_args,
            stdin_payload: Some(prompt.to_string()),
            stream_protocol: StreamProtocol::PlainText,
        });
    }

    let missing_err = match agent.provider {
        AgentProvider::Cursor => {
            "未检测到本地 cursor-agent / agent CLI，请在 Agents 页检查运行时状态"
        }
        AgentProvider::Codex => "未检测到本地 codex CLI",
        AgentProvider::Antigravity => {
            "未检测到本地 agy (Antigravity) CLI，请在 Agents 页检查运行时状态"
        }
        AgentProvider::Gemini => "未检测到本地 gemini CLI",
        AgentProvider::Codebuddy => "未检测到本地 codebuddy CLI",
        AgentProvider::Claude => "未检测到本地 claude CLI",
        AgentProvider::Opencode => "未检测到本地 opencode CLI",
        AgentProvider::Custom => unreachable!(),
    };
    let resolved = resolve_existing_runtime_path(&agent.provider, runtimes, runtimes_cfg)
        .ok_or_else(|| missing_err.to_string())?;
    let (args, preview, stream_protocol) =
        build_standard_provider_args(agent, extra, resume_session_id, image_paths);
    let (program, full_args) = wrap_windows_executable(&resolved, args);
    Ok(ProviderCommandSpec {
        preview,
        program,
        args: full_args,
        stdin_payload: Some(prompt.to_string()),
        stream_protocol,
    })
}

fn model_preview(model: &str) -> String {
    if model.is_empty() {
        String::new()
    } else {
        format!(" --model {}", model)
    }
}

pub(crate) fn wrap_windows_executable(exe_path: &str, args: Vec<String>) -> (String, Vec<String>) {
    let lower = exe_path.to_ascii_lowercase();
    #[cfg(target_os = "windows")]
    {
        // For cursor-agent.cmd/.ps1, resolve node.exe + index.js directly to avoid cmd/PowerShell wrapper overhead & stdin issues
        if lower.ends_with("cursor-agent.ps1")
            || lower.ends_with("\\agent.ps1")
            || lower.ends_with("cursor-agent.cmd")
            || lower.ends_with("\\agent.cmd")
        {
            if let Some((node_exe, index_js)) = resolve_cursor_agent_node(Path::new(exe_path)) {
                let mut node_args = vec![index_js];
                node_args.extend(args);
                return (node_exe, node_args);
            }
        }
        if lower.ends_with(".cmd") || lower.ends_with(".bat") {
            let mut full = vec!["/D".to_string(), "/C".to_string(), exe_path.to_string()];
            full.extend(args);
            return ("cmd.exe".to_string(), full);
        }
        if lower.ends_with(".ps1") {
            let mut full = vec![
                "-NoProfile".to_string(),
                "-ExecutionPolicy".to_string(),
                "Bypass".to_string(),
                "-File".to_string(),
                exe_path.to_string(),
            ];
            full.extend(args);
            return ("powershell.exe".to_string(), full);
        }
    }
    let _ = lower;
    (exe_path.to_string(), args)
}

#[cfg(target_os = "windows")]
fn resolve_cursor_agent_node(ps1_path: &Path) -> Option<(String, String)> {
    let dir = ps1_path.parent()?;
    let direct_node = dir.join("node.exe");
    let direct_js = dir.join("index.js");
    if direct_node.is_file() && direct_js.is_file() {
        return Some((
            direct_node.to_string_lossy().to_string(),
            direct_js.to_string_lossy().to_string(),
        ));
    }
    let versions_dir = dir.join("versions");
    let mut dirs: Vec<PathBuf> = fs::read_dir(&versions_dir)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.is_dir() && p.join("node.exe").is_file() && p.join("index.js").is_file())
        .collect();
    dirs.sort();
    let latest = dirs.pop()?;
    Some((
        latest.join("node.exe").to_string_lossy().to_string(),
        latest.join("index.js").to_string_lossy().to_string(),
    ))
}

#[allow(clippy::too_many_arguments)]
fn run_agent_process(
    manager: &AdeManager,
    app: &AppHandle,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    seq: &mut u64,
    spec: &ProviderCommandSpec,
    cwd: &Path,
    cancel_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
) -> (AgentRunStatus, Option<i32>, Vec<String>) {
    let mut cmd = Command::new(&spec.program);
    cmd.args(&spec.args)
        .current_dir(cwd)
        .stdin(if spec.stdin_payload.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = match cmd.spawn() {
        Ok(c) => c,
        Err(err) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "stderr",
                format!("✗ 启动进程失败 ({}): {}", spec.program, err),
            );
            return (AgentRunStatus::Failed, Some(-1), Vec::new());
        }
    };

    let pid = child.id();
    if let Ok(mut g) = pid_slot.lock() {
        *g = Some(pid);
    }

    if let Some(payload) = &spec.stdin_payload {
        if let Some(mut stdin) = child.stdin.take() {
            let bytes = payload.as_bytes().to_vec();
            thread::spawn(move || {
                let _ = stdin.write_all(&bytes);
                let _ = stdin.flush();
            });
        }
    }

    if cancel_flag.load(Ordering::SeqCst) {
        kill_process_tree(pid);
    }

    let shared_seq = Arc::new(Mutex::new(*seq));
    let stdout_lines = Arc::new(Mutex::new(Vec::<String>::new()));

    let stdout_handle = child.stdout.take().map(|out| {
        spawn_agent_pipe_reader(
            out,
            "stdout".into(),
            spec.stream_protocol,
            manager.clone(),
            app.clone(),
            issue_id.to_string(),
            agent.clone(),
            run_id.to_string(),
            shared_seq.clone(),
            Some(stdout_lines.clone()),
        )
    });

    let stderr_handle = child.stderr.take().map(|err| {
        spawn_agent_pipe_reader(
            err,
            "stderr".into(),
            StreamProtocol::PlainText,
            manager.clone(),
            app.clone(),
            issue_id.to_string(),
            agent.clone(),
            run_id.to_string(),
            shared_seq.clone(),
            None,
        )
    });

    let exit_result = child.wait();
    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }
    if let Ok(mut g) = pid_slot.lock() {
        *g = None;
    }
    if let Ok(s) = shared_seq.lock() {
        *seq = *s;
    }

    let captured = stdout_lines
        .lock()
        .map(|v| v.clone())
        .unwrap_or_default();

    if cancel_flag.load(Ordering::SeqCst) {
        push_agent_log(manager, app, run_id, seq, "system", "■ 运行已被用户停止".into());
        return (AgentRunStatus::Cancelled, None, captured);
    }

    match exit_result {
        Ok(status) => {
            let code = status.code().unwrap_or(-1);
            if code == 0 {
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "system",
                    "✓ Agent 运行完成 (exit 0)".into(),
                );
                (AgentRunStatus::Succeeded, Some(0), captured)
            } else {
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "stderr",
                    format!("✗ Agent 进程异常退出 (exit {})", code),
                );
                (AgentRunStatus::Failed, Some(code), captured)
            }
        }
        Err(err) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "stderr",
                format!("✗ 等待进程结束失败: {}", err),
            );
            (AgentRunStatus::Failed, Some(-1), captured)
        }
    }
}

#[derive(Debug, Default)]
struct DecodedStreamEvents {
    session_id: Option<String>,
    /// `(stream_name, line_text)` where `stream_name` is `"stdout" | "stderr" | "system"`
    lines: Vec<(&'static str, String)>,
}

/// Deep JSONL stream decoder that encapsulates protocol differences across
/// Cursor Agent, Claude Code, Codex, and Gemini CLI so callers
/// only receive clean Markdown stdout lines, concise system tool lines, and captured session IDs.
struct StreamLineDecoder {
    protocol: StreamProtocol,
    saw_assistant_text: bool,
    gemini_delta_buf: String,
}

impl StreamLineDecoder {
    fn new(protocol: StreamProtocol) -> Self {
        Self {
            protocol,
            saw_assistant_text: false,
            gemini_delta_buf: String::new(),
        }
    }

    fn decode_line(&mut self, raw: &str) -> DecodedStreamEvents {
        let mut out = DecodedStreamEvents::default();
        if self.protocol == StreamProtocol::PlainText {
            out.lines.push(("stdout", raw.to_string()));
            return out;
        }

        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return out;
        }

        let Ok(val) = serde_json::from_str::<serde_json::Value>(trimmed) else {
            // Non-JSON diagnostic or banner text: pass through gracefully without silent drops
            out.lines.push(("stdout", raw.to_string()));
            return out;
        };

        let Some(obj) = val.as_object() else {
            out.lines.push(("stdout", raw.to_string()));
            return out;
        };

        match self.protocol {
            StreamProtocol::PlainText => unreachable!(),
            StreamProtocol::ClaudeCursorStreamJson => {
                if let Some(sid) = obj
                    .get("session_id")
                    .or_else(|| obj.get("sessionId"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    out.session_id = Some(sid.to_string());
                }
                let ev_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match ev_type {
                    "assistant" => {
                        if let Some(blocks) = obj
                            .get("message")
                            .and_then(|m| m.get("content"))
                            .and_then(|c| c.as_array())
                        {
                            for block in blocks {
                                let btype = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                if btype == "text" {
                                    if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                                        if !text.is_empty() {
                                            self.saw_assistant_text = true;
                                            push_multiline(&mut out.lines, "stdout", text);
                                        }
                                    }
                                } else if btype == "tool_use" {
                                    let name = block
                                        .get("name")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("tool");
                                    out.lines.push(("system", format!("⚙ 调用工具: {}", name)));
                                }
                            }
                        }
                    }
                    "tool_call" => {
                        let subtype = obj.get("subtype").and_then(|v| v.as_str()).unwrap_or("");
                        if subtype == "started" {
                            if let Some(tool_name) = extract_cursor_tool_name(obj) {
                                out.lines.push(("system", format!("⚙ 调用工具: {}", tool_name)));
                            }
                        }
                    }
                    "result" => {
                        let is_err = obj.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false);
                        if let Some(res_text) = obj.get("result").and_then(|v| v.as_str()) {
                            if is_err {
                                push_multiline(&mut out.lines, "stderr", res_text);
                            } else if !self.saw_assistant_text && !res_text.trim().is_empty() {
                                self.saw_assistant_text = true;
                                push_multiline(&mut out.lines, "stdout", res_text);
                            }
                        }
                    }
                    "error" => {
                        if let Some(msg) = obj
                            .get("error")
                            .and_then(|e| e.get("message").or(Some(e)))
                            .and_then(|v| v.as_str())
                        {
                            push_multiline(&mut out.lines, "stderr", msg);
                        }
                    }
                    _ => {}
                }
            }
            StreamProtocol::CodexJsonl => {
                let ev_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match ev_type {
                    "thread.started" => {
                        if let Some(tid) = obj
                            .get("thread_id")
                            .and_then(|v| v.as_str())
                            .filter(|s| !s.trim().is_empty())
                        {
                            out.session_id = Some(tid.to_string());
                        }
                    }
                    "item.completed" => {
                        if let Some(item) = obj.get("item").and_then(|v| v.as_object()) {
                            let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or("");
                            match item_type {
                                "agent_message" => {
                                    if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                                        if !text.is_empty() {
                                            self.saw_assistant_text = true;
                                            push_multiline(&mut out.lines, "stdout", text);
                                        }
                                    } else if let Some(arr) =
                                        item.get("content").and_then(|v| v.as_array())
                                    {
                                        for part in arr {
                                            if let Some(t) =
                                                part.get("text").and_then(|v| v.as_str())
                                            {
                                                if !t.is_empty() {
                                                    self.saw_assistant_text = true;
                                                    push_multiline(&mut out.lines, "stdout", t);
                                                }
                                            }
                                        }
                                    }
                                }
                                "command_execution" => {
                                    let cmd = item
                                        .get("command")
                                        .and_then(|v| v.as_str())
                                        .unwrap_or("shell");
                                    let exit_part = item
                                        .get("exit_code")
                                        .and_then(|v| v.as_i64())
                                        .map(|c| format!(" (exit {})", c))
                                        .unwrap_or_default();
                                    out.lines.push((
                                        "system",
                                        format!("⚙ $ {}{}", truncate_inline(cmd, 90), exit_part),
                                    ));
                                }
                                "file_change" => {
                                    out.lines.push(("system", "✎ 文件变更已写入".into()));
                                }
                                _ => {}
                            }
                        }
                    }
                    "error" | "turn.failed" => {
                        if let Some(msg) = obj
                            .get("message")
                            .or_else(|| obj.get("error").and_then(|e| e.get("message")))
                            .and_then(|v| v.as_str())
                        {
                            push_multiline(&mut out.lines, "stderr", msg);
                        }
                    }
                    _ => {}
                }
            }
            StreamProtocol::GeminiStreamJson => {
                if let Some(sid) = obj
                    .get("session_id")
                    .or_else(|| obj.get("sessionId"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    out.session_id = Some(sid.to_string());
                }
                let ev_type = obj.get("type").and_then(|v| v.as_str()).unwrap_or("");
                match ev_type {
                    "message" => {
                        let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("");
                        if role == "assistant" {
                            if let Some(content) = obj.get("content").and_then(|v| v.as_str()) {
                                let is_delta =
                                    obj.get("delta").and_then(|v| v.as_bool()).unwrap_or(false);
                                if is_delta {
                                    self.gemini_delta_buf.push_str(content);
                                    while let Some(idx) = self.gemini_delta_buf.find('\n') {
                                        let line = self.gemini_delta_buf[..idx]
                                            .trim_end_matches('\r')
                                            .to_string();
                                        self.gemini_delta_buf.drain(..=idx);
                                        self.saw_assistant_text = true;
                                        out.lines.push(("stdout", line));
                                    }
                                } else if !content.is_empty() {
                                    self.flush_gemini_buf(&mut out.lines);
                                    self.saw_assistant_text = true;
                                    push_multiline(&mut out.lines, "stdout", content);
                                }
                            }
                        }
                    }
                    "tool_use" => {
                        self.flush_gemini_buf(&mut out.lines);
                        let name = obj
                            .get("tool_name")
                            .or_else(|| obj.get("name"))
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool");
                        out.lines.push(("system", format!("⚙ 调用工具: {}", name)));
                    }
                    "result" => {
                        self.flush_gemini_buf(&mut out.lines);
                    }
                    "error" => {
                        self.flush_gemini_buf(&mut out.lines);
                        if let Some(msg) = obj.get("message").and_then(|v| v.as_str()) {
                            push_multiline(&mut out.lines, "stderr", msg);
                        }
                    }
                    _ => {}
                }
            }
            StreamProtocol::AntigravityStreamJson => {
                if let Some(sid) = obj
                    .get("conversation_id")
                    .or_else(|| obj.get("conversationId"))
                    .or_else(|| obj.get("session_id"))
                    .or_else(|| obj.get("sessionId"))
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.trim().is_empty())
                {
                    out.session_id = Some(sid.to_string());
                }
                let ev_type = obj
                    .get("event")
                    .or_else(|| obj.get("type"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                match ev_type {
                    "text_delta" | "delta" | "assistant_delta" => {
                        if let Some(chunk) = obj
                            .get("delta")
                            .or_else(|| obj.get("text"))
                            .or_else(|| obj.get("content"))
                            .and_then(|v| v.as_str())
                        {
                            self.gemini_delta_buf.push_str(chunk);
                            while let Some(idx) = self.gemini_delta_buf.find('\n') {
                                let line = self.gemini_delta_buf[..idx]
                                    .trim_end_matches('\r')
                                    .to_string();
                                self.gemini_delta_buf.drain(..=idx);
                                self.saw_assistant_text = true;
                                out.lines.push(("stdout", line));
                            }
                        }
                    }
                    "assistant" | "message" => {
                        let role = obj.get("role").and_then(|v| v.as_str()).unwrap_or("assistant");
                        if ev_type == "assistant" || role == "assistant" {
                            if let Some(content) = obj.get("content").and_then(|v| v.as_str()) {
                                if !content.is_empty() {
                                    self.flush_gemini_buf(&mut out.lines);
                                    self.saw_assistant_text = true;
                                    push_multiline(&mut out.lines, "stdout", content);
                                }
                            } else if let Some(blocks) = obj
                                .get("message")
                                .and_then(|m| m.get("content"))
                                .and_then(|c| c.as_array())
                            {
                                self.flush_gemini_buf(&mut out.lines);
                                for block in blocks {
                                    let btype = block.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                    if btype == "text" {
                                        if let Some(text) = block.get("text").and_then(|v| v.as_str()) {
                                            if !text.is_empty() {
                                                self.saw_assistant_text = true;
                                                push_multiline(&mut out.lines, "stdout", text);
                                            }
                                        }
                                    } else if btype == "tool_use" {
                                        let name = block
                                            .get("name")
                                            .and_then(|v| v.as_str())
                                            .unwrap_or("tool");
                                        out.lines.push(("system", format!("⚙ 调用工具: {}", name)));
                                    }
                                }
                            } else if let Some(text) = obj
                                .get("message")
                                .and_then(|m| m.get("content"))
                                .and_then(|c| c.as_str())
                            {
                                if !text.is_empty() {
                                    self.flush_gemini_buf(&mut out.lines);
                                    self.saw_assistant_text = true;
                                    push_multiline(&mut out.lines, "stdout", text);
                                }
                            }
                        }
                    }
                    "tool_call" | "tool_use" => {
                        self.flush_gemini_buf(&mut out.lines);
                        let name = obj
                            .get("tool_name")
                            .or_else(|| obj.get("name"))
                            .or_else(|| obj.get("tool").and_then(|t| t.get("name")))
                            .and_then(|v| v.as_str())
                            .unwrap_or("tool");
                        out.lines.push(("system", format!("⚙ 调用工具: {}", name)));
                    }
                    "result" => {
                        self.flush_gemini_buf(&mut out.lines);
                        let is_err = obj.get("is_error").and_then(|v| v.as_bool()).unwrap_or(false);
                        if let Some(res_text) = obj
                            .get("result")
                            .or_else(|| obj.get("text"))
                            .or_else(|| obj.get("content"))
                            .and_then(|v| v.as_str())
                        {
                            if is_err {
                                push_multiline(&mut out.lines, "stderr", res_text);
                            } else if !self.saw_assistant_text && !res_text.trim().is_empty() {
                                self.saw_assistant_text = true;
                                push_multiline(&mut out.lines, "stdout", res_text);
                            }
                        }
                    }
                    "error" => {
                        self.flush_gemini_buf(&mut out.lines);
                        if let Some(msg) = obj
                            .get("message")
                            .or_else(|| obj.get("error").and_then(|e| e.get("message").or(Some(e))))
                            .and_then(|v| v.as_str())
                        {
                            push_multiline(&mut out.lines, "stderr", msg);
                        }
                    }
                    _ => {}
                }
            }
        }

        out
    }

    fn finish(&mut self) -> DecodedStreamEvents {
        let mut out = DecodedStreamEvents::default();
        self.flush_gemini_buf(&mut out.lines);
        out
    }

    fn flush_gemini_buf(&mut self, lines: &mut Vec<(&'static str, String)>) {
        if !self.gemini_delta_buf.is_empty() {
            let tail = std::mem::take(&mut self.gemini_delta_buf);
            self.saw_assistant_text = true;
            push_multiline(lines, "stdout", &tail);
        }
    }
}

fn push_multiline(lines: &mut Vec<(&'static str, String)>, stream: &'static str, text: &str) {
    let normalized = text.replace("\r\n", "\n");
    for line in normalized.split('\n') {
        lines.push((stream, line.to_string()));
    }
}

fn truncate_inline(text: &str, max_chars: usize) -> String {
    let clean = text.replace(['\r', '\n'], " ");
    if clean.chars().count() > max_chars {
        format!("{}…", clean.chars().take(max_chars).collect::<String>())
    } else {
        clean
    }
}

fn extract_cursor_tool_name(obj: &serde_json::Map<String, serde_json::Value>) -> Option<String> {
    let tc = obj.get("tool_call")?.as_object()?;
    let is_meta = |k: &str| {
        matches!(
            k,
            "hookAdditionalContexts"
                | "hook_additional_contexts"
                | "id"
                | "callId"
                | "call_id"
                | "type"
                | "subtype"
                | "status"
        )
    };
    let (key, val) = tc
        .iter()
        .find(|(k, _)| k.ends_with("ToolCall") || k.ends_with("toolCall"))
        .or_else(|| tc.iter().find(|(k, _)| !is_meta(k)))
        .or_else(|| tc.iter().next())?;
    let label = key
        .trim_end_matches("ToolCall")
        .trim_end_matches("toolCall");
    let base = if label.is_empty() {
        key.as_str()
    } else {
        label
    };

    // Extract a short target hint (path / pattern / command) when available
    let args_obj = val
        .as_object()
        .and_then(|v| v.get("args").and_then(|a| a.as_object()).or(Some(v)));
    let hint = args_obj.and_then(|a| {
        a.get("path")
            .or_else(|| a.get("filePath"))
            .or_else(|| a.get("target_file"))
            .or_else(|| a.get("pattern"))
            .or_else(|| a.get("command"))
            .or_else(|| a.get("globPattern"))
            .or_else(|| a.get("name"))
            .and_then(|s| s.as_str())
    });

    match hint.map(|s| s.trim()).filter(|s| !s.is_empty()) {
        Some(h) => Some(format!("{}: {}", base, truncate_inline(h, 64))),
        None => Some(base.to_string()),
    }
}

#[allow(clippy::too_many_arguments)]
fn spawn_agent_pipe_reader<R: Read + Send + 'static>(
    reader: R,
    stream: String,
    protocol: StreamProtocol,
    manager: AdeManager,
    app: AppHandle,
    issue_id: String,
    agent: AgentProfile,
    run_id: String,
    shared_seq: Arc<Mutex<u64>>,
    capture: Option<Arc<Mutex<Vec<String>>>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf_reader = BufReader::new(reader);
        let mut raw_line = Vec::with_capacity(256);
        let mut decoder = StreamLineDecoder::new(protocol);
        let mut last_recorded_sid: Option<String> = None;

        let emit_decoded = |decoded: DecodedStreamEvents,
                            last_sid: &mut Option<String>| {
            if let Some(sid) = decoded.session_id {
                if last_sid.as_deref() != Some(sid.as_str()) {
                    record_captured_session(&manager, &issue_id, &agent, &run_id, &sid);
                    *last_sid = Some(sid);
                }
            }
            for (ev_stream, text) in decoded.lines {
                let target_stream = if stream == "stderr" {
                    "stderr"
                } else {
                    ev_stream
                };
                if target_stream == "stdout" {
                    if let Some(cap) = &capture {
                        if let Ok(mut list) = cap.lock() {
                            if list.len() < MAX_LOGS_PER_AGENT_RUN {
                                list.push(text.clone());
                            }
                        }
                    }
                }
                let line_seq = {
                    let mut guard = shared_seq.lock().unwrap_or_else(|e| e.into_inner());
                    let cur = *guard;
                    *guard += 1;
                    cur
                };
                append_agent_log(&manager, &app, &run_id, line_seq, target_stream, text);
            }
        };

        loop {
            raw_line.clear();
            match buf_reader.read_until(b'\n', &mut raw_line) {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(raw_line.last(), Some(b'\n' | b'\r')) {
                        raw_line.pop();
                    }
                    let text = decode_lossy(&raw_line);
                    let decoded = decoder.decode_line(&text);
                    emit_decoded(decoded, &mut last_recorded_sid);
                }
                Err(_) => break,
            }
        }

        let tail = decoder.finish();
        emit_decoded(tail, &mut last_recorded_sid);
    })
}

fn push_agent_log(
    manager: &AdeManager,
    app: &AppHandle,
    run_id: &str,
    seq: &mut u64,
    stream: &str,
    text: String,
) {
    let cur = *seq;
    *seq += 1;
    append_agent_log(manager, app, run_id, cur, stream, text);
}

fn append_agent_log(
    manager: &AdeManager,
    app: &AppHandle,
    run_id: &str,
    seq: u64,
    stream: &str,
    text: String,
) {
    let line = LogLine {
        seq,
        timestamp_ms: now_ms(),
        stream: stream.to_string(),
        text,
    };

    if let Ok(mut st) = manager.state.lock() {
        if let Some(run) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.logs.push(line.clone());
            if run.logs.len() > MAX_LOGS_PER_AGENT_RUN {
                let overflow = run.logs.len() - MAX_LOGS_PER_AGENT_RUN;
                run.logs.drain(0..overflow);
            }
        }
    }

    let _ = app.emit(
        "ade-event",
        AdeStreamEvent::RunLogAppended {
            run_id: run_id.to_string(),
            line,
        },
    );
}

// ---------- Prompt Construction & Output Summary ----------

fn is_legacy_default_instructions(text: &str, project_cfg: &ProjectConfig) -> bool {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return false;
    }
    trimmed == project_cfg.defaults.coder_instructions.trim()
        || trimmed == project_cfg.defaults.default_instructions.trim()
}

fn clip_chars(text: &str, max_chars: usize) -> String {
    let trimmed = text.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_string();
    }
    let prefix: String = trimmed.chars().take(max_chars).collect();
    format!("{}…（已截断）", prefix.trim_end())
}

fn strip_fresh_slash_prefix(text: &str) -> &str {
    let trimmed = text.trim();
    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("/fresh ") || lower.starts_with("/fresh\n") {
        trimmed[6..].trim()
    } else if lower == "/fresh" {
        ""
    } else {
        trimmed
    }
}

/// Builds the user prompt sent to the CLI agent on a fresh session.
/// Intentionally minimal: coding agent CLIs already inject their own system prompts,
pub(crate) fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = if chunk.len() > 1 { chunk[1] as u32 } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] as u32 } else { 0 };
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

pub(crate) fn base64_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut vals: Vec<u8> = Vec::with_capacity(input.len());
    let mut pad = 0usize;
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' => vals.push(b - b'A'),
            b'a'..=b'z' => vals.push(b - b'a' + 26),
            b'0'..=b'9' => vals.push(b - b'0' + 52),
            b'+' | b'-' => vals.push(62),
            b'/' | b'_' => vals.push(63),
            b'=' => {
                pad += 1;
                vals.push(0);
            }
            b' ' | b'\n' | b'\r' | b'\t' => {}
            _ => return Err("图片 Base64 数据包含非法字符".into()),
        }
    }
    if vals.len() % 4 != 0 || pad > 2 {
        return Err("图片 Base64 长度无效".into());
    }
    let mut out = Vec::with_capacity((vals.len() / 4) * 3);
    for chunk in vals.chunks_exact(4) {
        let triple = ((chunk[0] as u32) << 18)
            | ((chunk[1] as u32) << 12)
            | ((chunk[2] as u32) << 6)
            | (chunk[3] as u32);
        out.push(((triple >> 16) & 0xFF) as u8);
        out.push(((triple >> 8) & 0xFF) as u8);
        out.push((triple & 0xFF) as u8);
    }
    for _ in 0..pad {
        out.pop();
    }
    Ok(out)
}

fn normalize_image_mime(raw_mime: &str, file_name: &str) -> String {
    let low = raw_mime.trim().to_ascii_lowercase();
    if low == "image/jpeg" || low == "image/jpg" {
        return "image/jpeg".into();
    }
    if matches!(
        low.as_str(),
        "image/png" | "image/webp" | "image/gif" | "image/bmp"
    ) {
        return low;
    }
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png");
    mime_for_image_ext(ext).to_string()
}

fn image_extension_for_mime(mime: &str) -> &'static str {
    match mime {
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        "image/bmp" => "bmp",
        _ => "png",
    }
}

pub(crate) fn mime_for_image_ext(ext: &str) -> &'static str {
    match ext.to_ascii_lowercase().as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "bmp" => "image/bmp",
        _ => "image/png",
    }
}

fn sanitize_attachment_name(raw_name: &str, fallback_id: &str, ext: &str) -> String {
    let base = Path::new(raw_name.trim())
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .trim();
    if base.is_empty() {
        format!("{}.{}", fallback_id, ext)
    } else {
        base.to_string()
    }
}

/// Collects existing local image paths relevant to this Agent turn (deduplicated, preserving order).
/// - When resuming an active session, only forwards images from the latest human comment.
/// - On a fresh/first turn, includes Issue-level attachments plus recent human comment attachments.
fn collect_turn_image_paths(issue: &Issue, resumed: bool, fresh_session: bool) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    let mut push_valid = |attachments: &[ImageAttachment]| {
        for att in attachments {
            let p = att.path.trim();
            if !p.is_empty() && Path::new(p).is_file() && seen.insert(p.to_string()) {
                out.push(p.to_string());
            }
        }
    };

    if resumed {
        if let Some(last_human) = issue
            .comments
            .iter()
            .rev()
            .find(|c| c.author_type == "human")
        {
            push_valid(&last_human.attachments);
        }
        return out;
    }

    push_valid(&issue.attachments);
    if fresh_session {
        if let Some(last_human) = issue
            .comments
            .iter()
            .rev()
            .find(|c| c.author_type == "human")
        {
            push_valid(&last_human.attachments);
        }
    } else {
        for c in issue.comments.iter().rev().take(4).rev() {
            if c.author_type == "human" {
                push_valid(&c.attachments);
            }
        }
    }
    out
}

pub(crate) fn append_image_paths_to_prompt(prompt: &str, image_paths: &[String]) -> String {
    let valid: Vec<&str> = image_paths
        .iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .collect();
    if valid.is_empty() {
        return prompt.to_string();
    }
    let mut block = String::from("[附带图片，请直接查看/读取以下本地图片文件]\n");
    for p in valid {
        block.push_str("- ");
        block.push_str(p);
        block.push('\n');
    }
    let trimmed = prompt.trim();
    if trimmed.is_empty() {
        block.trim_end().to_string()
    } else {
        format!("{}\n\n{}", trimmed, block.trim_end())
    }
}

/// working directory context, and project rules (`AGENTS.md`, `CLAUDE.md`, `.cursor/rules`).
/// When `fresh_session` is true (`/fresh` or "新开会话"), historical comments are omitted
/// completely so the new session truly starts clean.
fn build_agent_prompt(
    agent: &AgentProfile,
    issue: &Issue,
    note: Option<&str>,
    fresh_session: bool,
) -> String {
    const MAX_HISTORY_COMMENTS: usize = 4;
    const MAX_COMMENT_CHARS: usize = 1500;
    const MAX_TOTAL_HISTORY_CHARS: usize = 3500;

    let mut parts = Vec::new();

    let instructions = agent.instructions.trim();
    if !instructions.is_empty() {
        parts.push(instructions.to_string());
    }

    let title = issue.title.trim();
    let desc = issue.description.trim();
    match (title.is_empty(), desc.is_empty()) {
        (false, false) => parts.push(format!("{}\n\n{}", title, desc)),
        (false, true) => parts.push(title.to_string()),
        (true, false) => parts.push(desc.to_string()),
        (true, true) => {}
    }

    let extra = note.map(strip_fresh_slash_prefix).filter(|s| !s.is_empty());

    if !fresh_session && !issue.comments.is_empty() {
        let mut selected: Vec<String> = Vec::new();
        let mut used_chars = 0usize;
        for c in issue.comments.iter().rev().take(MAX_HISTORY_COMMENTS) {
            let body = strip_fresh_slash_prefix(&c.body);
            if body.is_empty() {
                continue;
            }
            let remaining = MAX_TOTAL_HISTORY_CHARS.saturating_sub(used_chars);
            if remaining < 80 {
                break;
            }
            let limit = MAX_COMMENT_CHARS.min(remaining);
            let clipped = clip_chars(body, limit);
            used_chars = used_chars.saturating_add(clipped.chars().count());
            selected.push(format!("[{}]: {}", c.author_name, clipped));
        }
        selected.reverse();
        if !selected.is_empty() {
            parts.push(selected.join("\n"));
        }
    }

    if let Some(extra_text) = extra {
        let duplicated_last = !fresh_session
            && issue
                .comments
                .last()
                .map(|c| strip_fresh_slash_prefix(&c.body) == extra_text)
                .unwrap_or(false);
        if !duplicated_last {
            parts.push(extra_text.to_string());
        }
    }

    parts.join("\n\n")
}

/// Incremental follow-up prompt used when resuming an existing CLI session.
/// Forwards the user's message directly without extra wrapper boilerplate.
fn build_resume_prompt(issue: &Issue, note: Option<&str>) -> String {
    if let Some(extra_note) = note.map(strip_fresh_slash_prefix).filter(|s| !s.is_empty()) {
        return extra_note.to_string();
    }
    if let Some(last_human) = issue
        .comments
        .iter()
        .rev()
        .find(|c| c.author_type == "human")
    {
        let cleaned = strip_fresh_slash_prefix(&last_human.body);
        if !cleaned.is_empty() {
            return cleaned.to_string();
        }
    }
    issue.title.trim().to_string()
}

fn summarize_agent_output(
    stdout_lines: &[String],
    status: &AgentRunStatus,
    changed_files: &[String],
) -> String {
    const MAX_OUTPUT_CHARS: usize = 120_000;

    // Trim leading/trailing blank lines while preserving internal blank lines for valid Markdown
    let first_non_empty = stdout_lines.iter().position(|l| !l.trim().is_empty());
    let last_non_empty = stdout_lines.iter().rposition(|l| !l.trim().is_empty());
    let raw_output = match (first_non_empty, last_non_empty) {
        (Some(start), Some(end)) if start <= end => stdout_lines[start..=end].join("\n"),
        _ => String::new(),
    };

    let full_output = if raw_output.chars().count() > MAX_OUTPUT_CHARS {
        let clipped: String = raw_output.chars().take(MAX_OUTPUT_CHARS).collect();
        format!("{}\n\n…（输出超过 120,000 字符，其余内容请查看原始日志）", clipped)
    } else {
        raw_output
    };

    let mut out = String::new();
    match status {
        AgentRunStatus::Succeeded => {
            if full_output.is_empty() {
                out.push_str("已完成本轮 Agent 执行。");
            } else {
                out.push_str(&full_output);
            }
        }
        AgentRunStatus::Failed => {
            out.push_str("> Agent 执行未正常结束，请查看原始日志排查。");
            if !full_output.is_empty() {
                out.push_str("\n\n");
                out.push_str(&full_output);
            }
        }
        AgentRunStatus::Cancelled => {
            out.push_str("> 本轮 Agent 执行已被手动停止。");
            if !full_output.is_empty() {
                out.push_str("\n\n");
                out.push_str(&full_output);
            }
        }
        AgentRunStatus::WaitingQuota => {
            out.push_str("> 模型额度受限，正在等待冷却结束后自动续跑。");
            if !full_output.is_empty() {
                out.push_str("\n\n");
                out.push_str(&full_output);
            }
        }
        AgentRunStatus::Running => {
            out.push_str("Agent 执行中。");
        }
    }

    if !changed_files.is_empty() {
        out.push_str("\n\n---\n**本次变更文件**：\n");
        for f in changed_files.iter().take(24) {
            out.push_str(&format!("- `{}`\n", f));
        }
        if changed_files.len() > 24 {
            out.push_str(&format!("- … 其余 {} 个文件\n", changed_files.len() - 24));
        }
    }

    out
}

// ---------- Local Runtime Discovery ----------

fn default_local_cli_candidates(provider: &AgentProvider) -> &'static [&'static str] {
    match provider {
        AgentProvider::Cursor => &["cursor-agent", "agent"],
        AgentProvider::Codex => &["codex"],
        AgentProvider::Antigravity => &["agy"],
        AgentProvider::Gemini => &["gemini"],
        AgentProvider::Codebuddy => &["codebuddy", "codebuddy-code", "cbc"],
        AgentProvider::Claude => &["claude"],
        AgentProvider::Opencode => &["opencode"],
        AgentProvider::Custom => &[],
    }
}

fn resolved_cli_candidates(
    provider: &AgentProvider,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    if let Some(custom) = runtimes_cfg.cli_candidates.get(provider.key()) {
        for c in custom {
            let trimmed = c.trim();
            if !trimmed.is_empty() && !out.iter().any(|x| x == trimmed) {
                out.push(trimmed.to_string());
            }
        }
    }
    for d in default_local_cli_candidates(provider) {
        if !out.iter().any(|x| x == d) {
            out.push((*d).to_string());
        }
    }
    out
}

pub fn detect_local_runtimes(runtimes_cfg: &RuntimeOverridesConfig) -> Vec<RuntimeInfo> {
    let defs: &[(AgentProvider, &str)] = &[
        (AgentProvider::Cursor, "Cursor Agent"),
        (AgentProvider::Codex, "Codex"),
        (AgentProvider::Antigravity, "Antigravity"),
        (AgentProvider::Gemini, "Gemini CLI"),
        (AgentProvider::Codebuddy, "CodeBuddy"),
        (AgentProvider::Claude, "Claude Code"),
        (AgentProvider::Opencode, "OpenCode"),
    ];

    defs.iter()
        .map(|(provider, display)| {
            let candidates = resolved_cli_candidates(provider, runtimes_cfg);
            let found = candidates
                .iter()
                .find_map(|cmd| resolve_cli_on_machine(cmd).map(|p| (cmd.clone(), p)));
            match found {
                Some((cmd_name, path)) => {
                    let install = inspect_local_runtime_install(provider, &path, runtimes_cfg);
                    RuntimeInfo {
                        provider: provider.clone(),
                        display_name: (*display).to_string(),
                        command_name: cmd_name,
                        available: true,
                        resolved_path: Some(path),
                        version_hint: install.current_version.or_else(|| Some("本地已就绪".into())),
                    }
                }
                None => RuntimeInfo {
                    provider: provider.clone(),
                    display_name: (*display).to_string(),
                    command_name: candidates.first().cloned().unwrap_or_default(),
                    available: false,
                    resolved_path: None,
                    version_hint: None,
                },
            }
        })
        .collect()
}

pub(crate) fn resolve_cli_on_machine(cmd: &str) -> Option<String> {
    // 1. Check well-known user shim paths directly (fast, zero subprocess cost!)
    let mut direct_candidates: Vec<PathBuf> = Vec::new();
    if let Ok(appdata) = std::env::var("APPDATA") {
        let npm_dir = PathBuf::from(&appdata).join("npm");
        direct_candidates.push(npm_dir.join(format!("{}.cmd", cmd)));
        direct_candidates.push(npm_dir.join(format!("{}.exe", cmd)));
        direct_candidates.push(npm_dir.join(format!("{}.ps1", cmd)));
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        let cursor_dir = PathBuf::from(&local).join("cursor-agent");
        direct_candidates.push(cursor_dir.join(format!("{}.cmd", cmd)));
        direct_candidates.push(cursor_dir.join(format!("{}.exe", cmd)));
        direct_candidates.push(cursor_dir.join(format!("{}.ps1", cmd)));

        let agy_dir = PathBuf::from(&local).join("agy").join("bin");
        direct_candidates.push(agy_dir.join(format!("{}.exe", cmd)));
        direct_candidates.push(agy_dir.join(format!("{}.cmd", cmd)));
        direct_candidates.push(agy_dir.join(format!("{}.ps1", cmd)));
    }
    if let Ok(profile) = std::env::var("USERPROFILE") {
        let base = PathBuf::from(&profile);
        for sub in &[".local\\bin", ".cargo\\bin"] {
            let dir = base.join(sub);
            direct_candidates.push(dir.join(format!("{}.exe", cmd)));
            direct_candidates.push(dir.join(format!("{}.cmd", cmd)));
        }
    }

    for candidate in direct_candidates {
        if candidate.is_file() {
            return Some(candidate.to_string_lossy().to_string());
        }
    }

    // 2. Scan PATH entries directly without spawning `where.exe`
    if let Ok(path_var) = std::env::var("PATH") {
        let exts = ["exe", "cmd", "bat", "ps1"];
        for dir in std::env::split_paths(&path_var) {
            for ext in exts {
                let p = dir.join(format!("{}.{}", cmd, ext));
                if p.is_file() {
                    return Some(p.to_string_lossy().to_string());
                }
            }
            let bare = dir.join(cmd);
            if bare.is_file() {
                return Some(bare.to_string_lossy().to_string());
            }
        }
    }

    // 3. For official OpenAI `codex`, also discover binaries bundled by the official
    //    Codex Desktop App (`%LOCALAPPDATA%\OpenAI\Codex\bin\*\codex.exe`) or IDE extensions
    //    so users don't need to install standalone `codex-cli` via npm.
    if cmd.eq_ignore_ascii_case("codex") {
        if let Some(bundled) = resolve_bundled_codex_binary() {
            return Some(bundled);
        }
    }

    None
}

fn is_codex_bundled_binary(path: &str) -> bool {
    let norm = path.replace('\\', "/").to_ascii_lowercase();
    norm.contains("/windowsapps/openai.codex")
        || norm.contains("/openai/codex/bin/")
        || norm.contains("/openai.chatgpt-")
        || norm.contains("/codex.app/contents/resources/")
}

pub fn resolve_existing_runtime_path(
    provider: &AgentProvider,
    runtimes: &[RuntimeInfo],
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Option<String> {
    let cached = runtimes
        .iter()
        .find(|r| r.provider == *provider && r.available)
        .and_then(|r| r.resolved_path.clone());
    if let Some(ref p) = cached {
        if Path::new(p).is_file() {
            return Some(p.clone());
        }
    }
    for cand in resolved_cli_candidates(provider, runtimes_cfg) {
        if let Some(fresh) = resolve_cli_on_machine(&cand) {
            if Path::new(&fresh).is_file() {
                return Some(fresh);
            }
        }
    }
    cached
}

pub(crate) fn resolve_bundled_codex_binary() -> Option<String> {
    let mut found: Vec<(std::time::SystemTime, PathBuf)> = Vec::new();
    let mut push_if_file = |p: PathBuf| {
        if p.is_file() {
            let mtime = p
                .metadata()
                .and_then(|m| m.modified())
                .unwrap_or(std::time::UNIX_EPOCH);
            found.push((mtime, p));
        }
    };

    #[cfg(target_os = "windows")]
    {
        // 1. Official OpenAI Codex MSIX Desktop App:
        //    `C:\Program Files\WindowsApps\OpenAI.Codex_<ver>_x64__...\app\resources\codex.exe`
        let mut found_msix = false;
        let program_files =
            std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".to_string());
        let win_apps = PathBuf::from(&program_files).join("WindowsApps");
        if let Ok(rd) = fs::read_dir(&win_apps) {
            for entry in rd.flatten() {
                let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                if name.starts_with("openai.codex_") {
                    let candidate = entry.path().join("app").join("resources").join("codex.exe");
                    if candidate.is_file() {
                        found_msix = true;
                        push_if_file(candidate);
                    }
                }
            }
        }
        // Fallback if WindowsApps directory listing is restricted by ACL: query Appx InstallLocation
        if !found_msix {
            if let Ok(out) = silent_command("powershell.exe")
                .args([
                    "-NoProfile",
                    "-Command",
                    "(Get-AppxPackage -Name 'OpenAI.Codex' | Sort-Object { [version]$_.Version } -Descending | Select-Object -First 1 -ExpandProperty InstallLocation)",
                ])
                .output()
            {
                if out.status.success() {
                    let loc = decode_lossy(&out.stdout).trim().to_string();
                    if !loc.is_empty() {
                        push_if_file(PathBuf::from(loc).join("app").join("resources").join("codex.exe"));
                    }
                }
            }
        }

        // 2. Legacy/cached Codex App extracted binaries: `%LOCALAPPDATA%\OpenAI\Codex\bin\<hash>\codex.exe`
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            let app_bin_root = PathBuf::from(&local).join("OpenAI").join("Codex").join("bin");
            push_if_file(app_bin_root.join("codex.exe"));
            if let Ok(rd) = fs::read_dir(&app_bin_root) {
                for entry in rd.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        push_if_file(p.join("codex.exe"));
                    }
                }
            }
        }

        // 3. Official OpenAI Codex IDE Extensions (VS Code / Cursor)
        if let Ok(profile) = std::env::var("USERPROFILE") {
            let base = PathBuf::from(&profile);
            for ext_root in [".vscode\\extensions", ".cursor\\extensions"] {
                let dir = base.join(ext_root);
                if let Ok(rd) = fs::read_dir(&dir) {
                    for entry in rd.flatten() {
                        let name = entry.file_name().to_string_lossy().to_ascii_lowercase();
                        if !name.starts_with("openai.chatgpt-") {
                            continue;
                        }
                        let bin_dir = entry.path().join("bin");
                        push_if_file(bin_dir.join("codex.exe"));
                        if let Ok(sub_rd) = fs::read_dir(&bin_dir) {
                            for sub in sub_rd.flatten() {
                                if sub.path().is_dir() {
                                    push_if_file(sub.path().join("codex.exe"));
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[cfg(target_os = "macos")]
    {
        push_if_file(PathBuf::from(
            "/Applications/Codex.app/Contents/Resources/codex",
        ));
    }

    found.sort_by(|a, b| b.0.cmp(&a.0));
    found
        .into_iter()
        .next()
        .map(|(_, p)| p.to_string_lossy().to_string())
}

// ---------- Initial Seeding & Helpers ----------

fn seed_initial_state(project_cfg: &ProjectConfig) -> PersistedAdeState {
    let now = now_ms();
    let runtimes = detect_local_runtimes(&project_cfg.runtimes);

    let is_avail = |p: AgentProvider| {
        runtimes
            .iter()
            .any(|r| r.provider == p && r.available)
    };

    let mut agents = Vec::new();
    let primary_provider = if is_avail(AgentProvider::Cursor) {
        AgentProvider::Cursor
    } else if is_avail(AgentProvider::Codex) {
        AgentProvider::Codex
    } else if is_avail(AgentProvider::Claude) {
        AgentProvider::Claude
    } else if is_avail(AgentProvider::Gemini) {
        AgentProvider::Gemini
    } else {
        AgentProvider::Cursor
    };

    agents.push(AgentProfile {
        id: "agent-ts-builder".into(),
        name: project_cfg.defaults.coder_name.clone(),
        role: project_cfg.defaults.coder_role.clone(),
        provider: primary_provider.clone(),
        avatar_color: "sky".into(),
        instructions: String::new(),
        model: String::new(),
        custom_command: String::new(),
        extra_args: String::new(),
        auto_move_to_review: true,
        ssh: None,
        codex_cloud: None,
        created_at_ms: now,
    });

    let secondary_provider = AgentProvider::Codex;

    agents.push(AgentProfile {
        id: "agent-architect".into(),
        name: "Architect".into(),
        role: "重构与缺陷排查 Agent".into(),
        provider: secondary_provider,
        avatar_color: "violet".into(),
        instructions: String::new(),
        model: String::new(),
        custom_command: String::new(),
        extra_args: String::new(),
        auto_move_to_review: true,
        ssh: None,
        codex_cloud: None,
        created_at_ms: now,
    });

    let reviewer_provider = if is_avail(AgentProvider::Gemini) {
        AgentProvider::Gemini
    } else if is_avail(AgentProvider::Claude) {
        AgentProvider::Claude
    } else {
        AgentProvider::Gemini
    };

    agents.push(AgentProfile {
        id: "agent-reviewer".into(),
        name: project_cfg.defaults.reviewer_name.clone(),
        role: project_cfg.defaults.reviewer_role.clone(),
        provider: reviewer_provider,
        avatar_color: "emerald".into(),
        instructions: String::new(),
        model: String::new(),
        custom_command: String::new(),
        extra_args: String::new(),
        auto_move_to_review: false,
        ssh: None,
        codex_cloud: None,
        created_at_ms: now,
    });

    let prefix = &project_cfg.issue_prefix;
    let issues = if !project_cfg.defaults.sample_issues.is_empty() {
        project_cfg
            .defaults
            .sample_issues
            .iter()
            .enumerate()
            .map(|(idx, s)| {
                let seq = idx + 1;
                let identifier = format!("{}-{}", prefix, seq);
                let status = if idx == 0 {
                    IssueStatus::Todo
                } else {
                    IssueStatus::Backlog
                };
                Issue {
                    id: format!("issue-{}-{}", seq, now),
                    identifier: identifier.clone(),
                    workspace_id: None,
                    title: s.title.clone(),
                    description: s.description.clone(),
                    status: status.clone(),
                    priority: if idx == 0 {
                        IssuePriority::High
                    } else {
                        IssuePriority::Medium
                    },
                    assignee_type: Some("agent".into()),
                    assignee_id: Some(if idx == 0 {
                        "agent-ts-builder".into()
                    } else {
                        "agent-reviewer".into()
                    }),
                    labels: s.labels.clone(),
                    position: 1000.0 * (seq as f64),
                    supervisor_agent_id: None,
                    attachments: Vec::new(),
                    comments: Vec::new(),
                    activities: vec![IssueActivity {
                        id: format!("act-{}-{}", now, seq),
                        kind: "created".into(),
                        actor_name: "Developer".into(),
                        summary: format!("创建了 {}", identifier),
                        from_status: None,
                        to_status: Some(status),
                        handoff_agent_id: if idx == 0 {
                            Some("agent-ts-builder".into())
                        } else {
                            None
                        },
                        created_at_ms: now,
                    }],
                    archived: false,
                    archived_at_ms: None,
                    created_at_ms: now,
                    updated_at_ms: now,
                }
            })
            .collect()
    } else {
        vec![
            Issue {
                id: format!("issue-1-{}", now),
                identifier: format!("{}-1", prefix),
                workspace_id: None,
                title: "梳理项目构建与自动化测试链路".into(),
                description: "检查当前工作区的编译脚本与测试流程，确认无类型告警或构建问题，并输出可优化项。".into(),
                status: IssueStatus::Todo,
                priority: IssuePriority::High,
                assignee_type: Some("agent".into()),
                assignee_id: Some("agent-ts-builder".into()),
                labels: vec!["Feature".into(), "Review".into()],
                position: 1000.0,
                supervisor_agent_id: None,
                attachments: Vec::new(),
                comments: Vec::new(),
                activities: vec![IssueActivity {
                    id: format!("act-{}-1", now),
                    kind: "created".into(),
                    actor_name: "Developer".into(),
                    summary: format!(
                        "创建了 {}-1（拖拽至 In Progress 或点击派发即可启动 Agent）",
                        prefix
                    ),
                    from_status: None,
                    to_status: Some(IssueStatus::Todo),
                    handoff_agent_id: Some("agent-ts-builder".into()),
                    created_at_ms: now,
                }],
                archived: false,
                archived_at_ms: None,
                created_at_ms: now,
                updated_at_ms: now,
            },
            Issue {
                id: format!("issue-2-{}", now),
                identifier: format!("{}-2", prefix),
                workspace_id: None,
                title: "代码质量与配置一致性巡检".into(),
                description: "审查近期代码变更与配置文件一致性，汇总潜在边界风险与改进建议。".into(),
                status: IssueStatus::Backlog,
                priority: IssuePriority::Medium,
                assignee_type: Some("agent".into()),
                assignee_id: Some("agent-reviewer".into()),
                labels: vec!["Config".into(), "Review".into()],
                position: 1000.0,
                supervisor_agent_id: None,
                attachments: Vec::new(),
                comments: Vec::new(),
                activities: vec![IssueActivity {
                    id: format!("act-{}-2", now),
                    kind: "created".into(),
                    actor_name: "Developer".into(),
                    summary: format!(
                        "创建了 {}-2（位于 Backlog，移出 Backlog 后将自动就绪）",
                        prefix
                    ),
                    from_status: None,
                    to_status: Some(IssueStatus::Backlog),
                    handoff_agent_id: None,
                    created_at_ms: now,
                }],
                archived: false,
                archived_at_ms: None,
                created_at_ms: now,
                updated_at_ms: now,
            },
        ]
    };

    let next_issue_seq = (issues.len() as u64) + 1;
    let mut handoffs = HashMap::new();
    handoffs.insert(IssueStatus::InReview, "agent-reviewer".into());

    PersistedAdeState {
        next_issue_seq,
        next_run_seq: 1,
        issues,
        agents,
        runs: Vec::new(),
        handoffs,
        auto_update_runtimes: true,
        auto_resume_on_quota: true,
        sessions: HashMap::new(),
    }
}

fn find_mentioned_agent(body: &str, agents: &[AgentProfile]) -> Option<String> {
    let lower = body.to_ascii_lowercase();
    for agent in agents {
        let handle = format!("@{}", agent.name.to_ascii_lowercase());
        let compact = format!(
            "@{}",
            agent.name.to_ascii_lowercase().replace(' ', "")
        );
        if lower.contains(&handle) || lower.contains(&compact) {
            return Some(agent.id.clone());
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeFileSig {
    exists: bool,
    is_file: bool,
    len: u64,
    mtime_nanos: Option<u128>,
    content_hash: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WorktreeEntry {
    tracked: bool,
    xy: String,
    sub: String,
    head_hash: String,
    index_hash: String,
    orig_path: Option<String>,
    file_sig: WorktreeFileSig,
}

#[derive(Debug, Clone)]
struct WorktreeSnapshot {
    head_oid: Option<String>,
    entries: HashMap<String, WorktreeEntry>,
}

fn collect_git_changed_files(project_root: &str) -> Vec<String> {
    let Ok(out) = silent_command("git")
        .args(["-C", project_root, "status", "--porcelain=v2", "-z"])
        .output()
    else {
        return Vec::new();
    };
    if !out.status.success() {
        return Vec::new();
    }
    let mut paths: Vec<String> = parse_porcelain_v2_z(&out.stdout)
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    paths.sort();
    paths
}

fn capture_worktree_snapshot(project_root: &str) -> Option<WorktreeSnapshot> {
    let out = silent_command("git")
        .args(["-C", project_root, "status", "--porcelain=v2", "-uall", "-z"])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }

    let head_oid = silent_command("git")
        .args(["-C", project_root, "rev-parse", "HEAD"])
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| decode_lossy(&o.stdout).trim().to_string())
        .filter(|s| !s.is_empty());

    let parsed = parse_porcelain_v2_z(&out.stdout);
    let untracked_count = parsed.iter().filter(|(_, e)| !e.tracked).count();
    let hash_untracked = untracked_count <= 200;
    let root_path = Path::new(project_root);

    let mut hashed_tracked = 0usize;
    let mut entries = HashMap::with_capacity(parsed.len());
    for (path, mut entry) in parsed {
        let max_hash_bytes = if entry.tracked && hashed_tracked < 256 {
            hashed_tracked += 1;
            Some(4 * 1024 * 1024)
        } else if !entry.tracked && hash_untracked {
            Some(512 * 1024)
        } else {
            None
        };
        entry.file_sig = stat_worktree_file(&root_path.join(&path), max_hash_bytes);
        entries.insert(path, entry);
    }

    Some(WorktreeSnapshot { head_oid, entries })
}

fn diff_worktree_snapshots(
    project_root: &str,
    before: &WorktreeSnapshot,
    after: &WorktreeSnapshot,
) -> Vec<String> {
    let mut changed = diff_snapshot_entries(&before.entries, &after.entries);

    if before.head_oid != after.head_oid {
        match (&before.head_oid, &after.head_oid) {
            (Some(b), Some(a)) => {
                if let Ok(out) = silent_command("git")
                    .args(["-C", project_root, "diff", "--name-only", "-z", b, a])
                    .output()
                {
                    if out.status.success() {
                        for chunk in out.stdout.split(|&byte| byte == 0) {
                            if !chunk.is_empty() {
                                changed.insert(String::from_utf8_lossy(chunk).into_owned());
                            }
                        }
                    }
                }
            }
            (None, Some(a)) => {
                if let Ok(out) = silent_command("git")
                    .args([
                        "-C",
                        project_root,
                        "diff-tree",
                        "--no-commit-id",
                        "--name-only",
                        "-r",
                        "-z",
                        "--root",
                        a,
                    ])
                    .output()
                {
                    if out.status.success() {
                        for chunk in out.stdout.split(|&byte| byte == 0) {
                            if !chunk.is_empty() {
                                changed.insert(String::from_utf8_lossy(chunk).into_owned());
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    changed.into_iter().collect()
}

fn diff_snapshot_entries(
    before: &HashMap<String, WorktreeEntry>,
    after: &HashMap<String, WorktreeEntry>,
) -> BTreeSet<String> {
    let mut changed = BTreeSet::new();
    for (path, after_entry) in after {
        match before.get(path) {
            None => {
                changed.insert(path.clone());
            }
            Some(before_entry) if before_entry != after_entry => {
                changed.insert(path.clone());
            }
            _ => {}
        }
    }
    for path in before.keys() {
        if !after.contains_key(path) {
            changed.insert(path.clone());
        }
    }
    changed
}

fn parse_porcelain_v2_z(bytes: &[u8]) -> Vec<(String, WorktreeEntry)> {
    let mut result = Vec::new();
    let empty_sig = WorktreeFileSig {
        exists: false,
        is_file: false,
        len: 0,
        mtime_nanos: None,
        content_hash: None,
    };

    let mut iter = bytes.split(|&b| b == 0);
    while let Some(raw) = iter.next() {
        if raw.is_empty() {
            continue;
        }
        let rec = String::from_utf8_lossy(raw);
        if let Some(rest) = rec.strip_prefix("1 ") {
            let parts: Vec<&str> = rest.splitn(8, ' ').collect();
            if parts.len() == 8 {
                let path = parts[7].to_string();
                result.push((
                    path,
                    WorktreeEntry {
                        tracked: true,
                        xy: parts[0].to_string(),
                        sub: parts[1].to_string(),
                        head_hash: parts[5].to_string(),
                        index_hash: parts[6].to_string(),
                        orig_path: None,
                        file_sig: empty_sig.clone(),
                    },
                ));
            }
        } else if let Some(rest) = rec.strip_prefix("2 ") {
            let parts: Vec<&str> = rest.splitn(9, ' ').collect();
            let orig = iter
                .next()
                .map(|b| String::from_utf8_lossy(b).into_owned());
            if parts.len() == 9 {
                let path = parts[8].to_string();
                result.push((
                    path,
                    WorktreeEntry {
                        tracked: true,
                        xy: parts[0].to_string(),
                        sub: parts[1].to_string(),
                        head_hash: parts[5].to_string(),
                        index_hash: parts[6].to_string(),
                        orig_path: orig,
                        file_sig: empty_sig.clone(),
                    },
                ));
            }
        } else if let Some(rest) = rec.strip_prefix("u ") {
            let parts: Vec<&str> = rest.splitn(10, ' ').collect();
            if parts.len() == 10 {
                let path = parts[9].to_string();
                result.push((
                    path,
                    WorktreeEntry {
                        tracked: true,
                        xy: parts[0].to_string(),
                        sub: parts[1].to_string(),
                        head_hash: parts[6].to_string(),
                        index_hash: parts[7].to_string(),
                        orig_path: None,
                        file_sig: empty_sig.clone(),
                    },
                ));
            }
        } else if let Some(path) = rec.strip_prefix("? ") {
            result.push((
                path.to_string(),
                WorktreeEntry {
                    tracked: false,
                    xy: "??".to_string(),
                    sub: String::new(),
                    head_hash: String::new(),
                    index_hash: String::new(),
                    orig_path: None,
                    file_sig: empty_sig.clone(),
                },
            ));
        }
    }

    result
}

fn stat_worktree_file(path: &Path, max_hash_bytes: Option<u64>) -> WorktreeFileSig {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return WorktreeFileSig {
            exists: false,
            is_file: false,
            len: 0,
            mtime_nanos: None,
            content_hash: None,
        };
    };
    let is_file = meta.file_type().is_file();
    let len = meta.len();
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos());
    let content_hash = if is_file {
        max_hash_bytes
            .filter(|&cap| len <= cap)
            .and_then(|_| fnv1a_64_file(path))
    } else {
        None
    };

    WorktreeFileSig {
        exists: true,
        is_file,
        len,
        mtime_nanos,
        content_hash,
    }
}

fn fnv1a_64_file(path: &Path) -> Option<u64> {
    let mut file = fs::File::open(path).ok()?;
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut buf = [0u8; 8192];
    loop {
        let n = file.read(&mut buf).ok()?;
        if n == 0 {
            break;
        }
        for &byte in &buf[..n] {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    Some(hash)
}

fn load_persisted(path: &Path) -> Option<PersistedAdeState> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn save_persisted(path: &Path, state: &PersistedAdeState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(state).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    fs::write(&tmp, &json).map_err(|e| e.to_string())?;
    fs::rename(&tmp, path).or_else(|_| fs::write(path, json)).map_err(|e| e.to_string())
}

pub(crate) fn split_shell_args(raw: &str) -> Vec<String> {
    let mut result = Vec::new();
    let mut current = String::new();
    let mut in_quotes = false;
    for ch in raw.chars() {
        match ch {
            '"' => in_quotes = !in_quotes,
            c if c.is_whitespace() && !in_quotes => {
                if !current.is_empty() {
                    result.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        result.push(current);
    }
    result
}

pub(crate) fn kill_process_tree(pid: u32) {
    #[cfg(target_os = "windows")]
    {
        let _ = silent_command("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .output();
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = silent_command("kill")
            .args(["-9", &pid.to_string()])
            .output();
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ==================== ACP & Local Model Discovery ====================

struct AcpProbeResult {
    acp_supported: bool,
    models: Vec<ModelOption>,
    current_model_id: Option<String>,
    agent_title: Option<String>,
}

fn discover_provider_models(
    workspace: &WorkspaceSnapshot,
    provider: &AgentProvider,
    custom_command: &str,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> ProviderModelsResponse {
    let runtimes = detect_local_runtimes(runtimes_cfg);
    let rt_path = runtimes
        .iter()
        .find(|r| &r.provider == provider)
        .and_then(|r| r.resolved_path.clone());
    let cwd = if Path::new(&workspace.project_root).is_dir() {
        PathBuf::from(&workspace.project_root)
    } else {
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    };

    match provider {
        AgentProvider::Cursor => {
            if let Some(exe) = rt_path {
                // 1. Prefer live ACP handshake (`cursor-agent acp` -> initialize + session/new)
                if let Ok(acp) = probe_acp_models(&exe, &["acp"], &cwd, 12) {
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some("通过 cursor-agent ACP (session/new) 实时读取".into()),
                        };
                    }
                }
                // 2. Fallback to `cursor-agent models` CLI
                if let Some((models, default_id)) = probe_cursor_cli_models(&exe, &cwd) {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models,
                        current_model_id: default_id,
                        source: "cli".into(),
                        acp_supported: true,
                        note: Some("通过 cursor-agent models CLI 读取".into()),
                    };
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: true,
                note: Some("未检测到本地 cursor-agent，可手动输入模型 ID".into()),
            }
        }

        AgentProvider::Codex => {
            if let Some(exe) = rt_path {
                if let Ok((models, default_id)) = probe_codex_app_server_models(&exe, &cwd, 12) {
                    if !models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models,
                            current_model_id: default_id,
                            source: "codex_app_server".into(),
                            acp_supported: true,
                            note: Some("通过官方 codex app-server (model/list) 实时读取".into()),
                        };
                    }
                }
            }
            if let Some((models, default_id, catalog_path)) = probe_codex_catalog_models() {
                return ProviderModelsResponse {
                    provider: provider.clone(),
                    models,
                    current_model_id: default_id,
                    source: "catalog_json".into(),
                    acp_supported: true,
                    note: Some(format!("读取自本地模型目录 {}", catalog_path)),
                };
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: preset_codex_models(),
                current_model_id: Some("gpt-6.3-astra".into()),
                source: "preset".into(),
                acp_supported: false,
                note: Some("未检测到本地官方 codex CLI，已加载预设模型列表".into()),
            }
        }

        AgentProvider::Antigravity => {
            let mut acp_supported = false;
            if let Some(exe) = rt_path {
                if let Ok(acp) = probe_acp_models(&exe, &["acp"], &cwd, 12) {
                    acp_supported = acp.acp_supported;
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some(format!(
                                "通过 Antigravity ACP (agy acp) 实时读取{}",
                                acp.agent_title
                                    .map(|t| format!(" ({})", t))
                                    .unwrap_or_default()
                            )),
                        };
                    }
                }
                if let Some((models, default_id)) = probe_antigravity_cli_models(&exe, &cwd) {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models,
                        current_model_id: default_id,
                        source: "cli".into(),
                        acp_supported: true,
                        note: Some("通过 agy models CLI 实时读取".into()),
                    };
                }
            }
            let (models, default_id) = preset_antigravity_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some(if acp_supported {
                    "已通过 ACP 握手确认 Antigravity CLI 在线，已提供预设模型列表".into()
                } else {
                    "未检测到本地 agy CLI 或尚未登录，已加载 Antigravity 常用模型列表".into()
                }),
            }
        }

        AgentProvider::Gemini => {
            let mut acp_supported = false;
            if let Some(exe) = rt_path {
                if let Ok(acp) = probe_acp_models(&exe, &["--experimental-acp"], &cwd, 10) {
                    acp_supported = acp.acp_supported;
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some("通过 Gemini CLI ACP (session/new) 实时读取".into()),
                        };
                    }
                }
            }
            let (models, default_id) = preset_gemini_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some(if acp_supported {
                    "已通过 ACP 握手确认 Gemini CLI 在线，但当前版本 session/new 未下发 models 字段，已提供预设列表".into()
                } else {
                    "已加载 Gemini CLI 常用模型列表".into()
                }),
            }
        }

        AgentProvider::Codebuddy => {
            let mut acp_supported = false;
            if let Some(exe) = rt_path {
                if let Ok(acp) = probe_acp_models(&exe, &["--acp"], &cwd, 12) {
                    acp_supported = acp.acp_supported;
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some("通过 CodeBuddy ACP (--acp) 实时读取".into()),
                        };
                    }
                }
                if let Some((models, default_id)) = probe_codebuddy_help_models(&exe) {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models,
                        current_model_id: default_id,
                        source: "cli".into(),
                        acp_supported,
                        note: Some("通过 codebuddy --help 实时读取支持模型列表".into()),
                    };
                }
            }
            let (models, default_id) = preset_codebuddy_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some("已加载 CodeBuddy 常用模型与别名列表".into()),
            }
        }

        AgentProvider::Claude => {
            let (models, default_id) = preset_claude_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported: false,
                note: Some("已加载 Claude Code 常用模型与别名列表".into()),
            }
        }

        AgentProvider::Opencode => {
            if let Some(exe) = rt_path {
                if let Ok(acp) = probe_acp_models(&exe, &["acp"], &cwd, 10) {
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some("通过 OpenCode ACP (session/new) 实时读取".into()),
                        };
                    }
                }
                if let Some(models) = probe_opencode_cli_models(&exe, &cwd) {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models,
                        current_model_id: None,
                        source: "cli".into(),
                        acp_supported: true,
                        note: Some("通过 opencode models 读取".into()),
                    };
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: true,
                note: Some("未检测到本地 opencode CLI".into()),
            }
        }

        AgentProvider::Custom => {
            if !custom_command.is_empty() {
                let parts = split_shell_args(custom_command);
                if let Some((first, rest)) = parts.split_first() {
                    let mut acp_args: Vec<&str> = rest.iter().map(|s| s.as_str()).collect();
                    acp_args.push("acp");
                    if let Ok(acp) = probe_acp_models(first, &acp_args, &cwd, 8) {
                        if !acp.models.is_empty() {
                            return ProviderModelsResponse {
                                provider: provider.clone(),
                                models: acp.models,
                                current_model_id: acp.current_model_id,
                                source: "acp".into(),
                                acp_supported: true,
                                note: Some(format!(
                                    "通过自定义 CLI ACP 实时读取{}",
                                    acp.agent_title
                                        .map(|t| format!(" ({})", t))
                                        .unwrap_or_default()
                                )),
                            };
                        }
                    }
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: false,
                note: Some("自定义 CLI 可手动输入模型 ID；若支持 ACP 子命令，填写命令后点击刷新可自动读取".into()),
            }
        }
    }
}

fn probe_acp_models(
    exe_path: &str,
    acp_args: &[&str],
    cwd: &Path,
    timeout_secs: u64,
) -> Result<AcpProbeResult, String> {
    let args_vec: Vec<String> = acp_args.iter().map(|s| (*s).to_string()).collect();
    let (program, full_args) = wrap_windows_executable(exe_path, args_vec);
    let session_cwd = cwd.to_string_lossy().to_string();
    probe_acp_over_command(&program, &full_args, Some(cwd), &session_cwd, timeout_secs)
}

fn probe_acp_over_command(
    program: &str,
    full_args: &[String],
    local_cwd: Option<&Path>,
    session_cwd: &str,
    timeout_secs: u64,
) -> Result<AcpProbeResult, String> {
    let mut cmd = Command::new(program);
    cmd.args(full_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Some(dir) = local_cwd {
        cmd.current_dir(dir);
    }

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| format!("spawn acp failed: {}", e))?;
    let pid = child.id();

    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "missing acp stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "missing acp stdout".to_string())?;

    let init_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "initialize",
        "params": {
            "protocolVersion": 1,
            "clientCapabilities": {},
            "clientInfo": { "name": "megacook", "version": "0.1.0" }
        }
    });
    let session_req = serde_json::json!({
        "jsonrpc": "2.0",
        "id": 2,
        "method": "session/new",
        "params": {
            "cwd": session_cwd,
            "mcpServers": []
        }
    });

    let _ = writeln!(stdin, "{}", init_req);
    let _ = writeln!(stdin, "{}", session_req);
    let _ = stdin.flush();

    let (tx, rx) = std::sync::mpsc::channel::<Result<AcpProbeResult, String>>();
    thread::spawn(move || {
        let mut reader = BufReader::new(stdout);
        let mut raw = Vec::with_capacity(4096);
        let mut acp_supported = false;
        let mut agent_title: Option<String> = None;

        loop {
            raw.clear();
            match reader.read_until(b'\n', &mut raw) {
                Ok(0) => break,
                Ok(_) => {
                    let line = String::from_utf8_lossy(&raw).trim().to_string();
                    if !line.starts_with('{') {
                        continue;
                    }
                    let Ok(val) = serde_json::from_str::<serde_json::Value>(&line) else {
                        continue;
                    };
                    let id = val.get("id").and_then(|v| v.as_i64());
                    if id == Some(1) {
                        if let Some(res) = val.get("result") {
                            acp_supported = true;
                            agent_title = res
                                .get("agentInfo")
                                .and_then(|a| a.get("title").or_else(|| a.get("name")))
                                .and_then(|s| s.as_str())
                                .map(|s| s.to_string());
                        }
                    } else if id == Some(2) {
                        if let Some(res) = val.get("result") {
                            acp_supported = true;
                            let (models, current_model_id) = parse_acp_session_models(res);
                            let _ = tx.send(Ok(AcpProbeResult {
                                acp_supported,
                                models,
                                current_model_id,
                                agent_title,
                            }));
                            return;
                        } else {
                            let _ = tx.send(Ok(AcpProbeResult {
                                acp_supported,
                                models: Vec::new(),
                                current_model_id: None,
                                agent_title,
                            }));
                            return;
                        }
                    }
                }
                Err(_) => break,
            }
        }
        let _ = tx.send(Ok(AcpProbeResult {
            acp_supported,
            models: Vec::new(),
            current_model_id: None,
            agent_title,
        }));
    });

    let recv = rx.recv_timeout(std::time::Duration::from_secs(timeout_secs));

    // Always clean up the ACP subprocess tree even on timeout so child MCP servers never leak
    drop(stdin);
    kill_process_tree(pid);
    let _ = child.wait();

    match recv {
        Ok(outcome) => outcome,
        Err(_) => Err("ACP model discovery timed out".to_string()),
    }
}

/// Parses models from an ACP `session/new` result object.
/// Supports both `models.availableModels` (and snake_case) and `configOptions` (id/category == "model").
pub(crate) fn parse_acp_session_models(result: &serde_json::Value) -> (Vec<ModelOption>, Option<String>) {
    let mut models: Vec<ModelOption> = Vec::new();
    let mut current_id: Option<String> = None;

    // 1. Standard ACP `models.availableModels` / `models.currentModelId`
    if let Some(models_obj) = result.get("models") {
        current_id = models_obj
            .get("currentModelId")
            .or_else(|| models_obj.get("current_model_id"))
            .and_then(|v| v.as_str())
            .map(|s| s.to_string());

        let arr = models_obj
            .get("availableModels")
            .or_else(|| models_obj.get("available_models"))
            .and_then(|v| v.as_array());

        if let Some(list) = arr {
            for item in list {
                let id = item
                    .get("modelId")
                    .or_else(|| item.get("model_id"))
                    .or_else(|| item.get("id"))
                    .and_then(|v| v.as_str())
                    .unwrap_or("")
                    .trim();
                if id.is_empty() {
                    continue;
                }
                let name = item
                    .get("name")
                    .or_else(|| item.get("displayName"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| id.to_string());
                let description = item
                    .get("description")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                let is_default = current_id.as_deref() == Some(id);
                models.push(ModelOption {
                    id: id.to_string(),
                    name,
                    description,
                    is_default,
                    ..Default::default()
                });
            }
        }
    }

    // 2. Newer ACP `configOptions` / `config_options` with `id == "model"` or `category == "model"`
    if models.is_empty() {
        let cfg_opts = result
            .get("configOptions")
            .or_else(|| result.get("config_options"))
            .and_then(|v| v.as_array());

        if let Some(opts) = cfg_opts {
            for opt in opts {
                let is_model_opt = opt
                    .get("id")
                    .and_then(|v| v.as_str())
                    .is_some_and(|s| s.eq_ignore_ascii_case("model"))
                    || opt
                        .get("category")
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("model"));
                if !is_model_opt {
                    continue;
                }
                current_id = opt
                    .get("currentValue")
                    .or_else(|| opt.get("current_value"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());

                if let Some(entries) = opt.get("options").and_then(|v| v.as_array()) {
                    collect_acp_config_values(entries, current_id.as_deref(), &mut models);
                }
            }
        }
    }

    (models, current_id)
}

fn collect_acp_config_values(
    entries: &[serde_json::Value],
    current_id: Option<&str>,
    out: &mut Vec<ModelOption>,
) {
    for entry in entries {
        // Grouped config option: { group, name, options: [...] }
        if let Some(nested) = entry.get("options").and_then(|v| v.as_array()) {
            collect_acp_config_values(nested, current_id, out);
            continue;
        }
        let id = entry
            .get("value")
            .or_else(|| entry.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if id.is_empty() {
            continue;
        }
        let name = entry
            .get("name")
            .or_else(|| entry.get("label"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| id.to_string());
        let description = entry
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        out.push(ModelOption {
            id: id.to_string(),
            name,
            description,
            is_default: current_id == Some(id),
            ..Default::default()
        });
    }
}

fn probe_cursor_cli_models(exe_path: &str, cwd: &Path) -> Option<(Vec<ModelOption>, Option<String>)> {
    let (program, full_args) = wrap_windows_executable(exe_path, vec!["models".into()]);
    let output = silent_command(&program)
        .args(&full_args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_cursor_models_text(&decode_lossy(&output.stdout))
}

fn parse_cursor_models_text(text: &str) -> Option<(Vec<ModelOption>, Option<String>)> {
    let mut models = Vec::new();
    let mut default_id = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if let Some((left, right)) = trimmed.split_once(" - ") {
            let id = left.trim();
            if id.is_empty() || id.contains(' ') {
                continue;
            }
            let name = right.trim().to_string();
            let is_default = name.to_ascii_lowercase().contains("(default)")
                || name.to_ascii_lowercase().contains("(current)");
            if is_default && default_id.is_none() {
                default_id = Some(id.to_string());
            }
            models.push(ModelOption {
                id: id.to_string(),
                name,
                description: None,
                is_default,
                ..Default::default()
            });
        }
    }
    if models.is_empty() {
        None
    } else {
        Some((models, default_id))
    }
}

fn probe_opencode_cli_models(exe_path: &str, cwd: &Path) -> Option<Vec<ModelOption>> {
    let (program, full_args) = wrap_windows_executable(exe_path, vec!["models".into()]);
    let output = silent_command(&program)
        .args(&full_args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_opencode_models_text(&decode_lossy(&output.stdout))
}

fn parse_opencode_models_text(text: &str) -> Option<Vec<ModelOption>> {
    let mut models = Vec::new();
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.contains('/') && !trimmed.contains(' ') {
            models.push(ModelOption {
                id: trimmed.to_string(),
                name: trimmed.to_string(),
                description: None,
                is_default: false,
                ..Default::default()
            });
        }
    }
    if models.is_empty() {
        None
    } else {
        Some(models)
    }
}

fn probe_codex_catalog_models() -> Option<(Vec<ModelOption>, Option<String>, String)> {
    let home = PathBuf::from(std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")).ok()?);
    let mut configured_default: Option<String> = None;
    let mut candidate_paths: Vec<PathBuf> = Vec::new();

    // Read `~/.codex/config.toml` for `model = "..."` and `model_catalog_json = '...'`
    let codex_cfg = home.join(".codex").join("config.toml");
    if let Ok(raw) = fs::read_to_string(&codex_cfg) {
        for line in raw.lines() {
            let trimmed = line.trim();
            if let Some(rest) = trimmed.strip_prefix("model =") {
                let val = rest.trim().trim_matches(['"', '\'']).to_string();
                if !val.is_empty() {
                    configured_default = Some(val);
                }
            } else if let Some(rest) = trimmed.strip_prefix("model_catalog_json =") {
                let val = rest.trim().trim_matches(['"', '\'']).to_string();
                if !val.is_empty() {
                    candidate_paths.push(PathBuf::from(val));
                }
            }
        }
    }

    // Also fall back to official Codex cached model catalog (`~/.codex/models_cache.json`)
    candidate_paths.push(home.join(".codex").join("models_cache.json"));

    for path in candidate_paths {
        let Ok(raw) = fs::read_to_string(&path) else {
            continue;
        };
        if let Some((models, default_id)) =
            parse_codex_catalog_json(&raw, configured_default.as_deref())
        {
            return Some((models, default_id, path.to_string_lossy().to_string()));
        }
    }

    None
}

fn parse_codex_catalog_json(
    raw: &str,
    configured_default: Option<&str>,
) -> Option<(Vec<ModelOption>, Option<String>)> {
    let val = serde_json::from_str::<serde_json::Value>(raw).ok()?;
    let arr = val.get("models").and_then(|v| v.as_array())?;
    let mut models = Vec::new();
    for item in arr {
        let slug = item
            .get("slug")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .unwrap_or("")
            .trim();
        if slug.is_empty() {
            continue;
        }
        let visibility = item
            .get("visibility")
            .and_then(|v| v.as_str())
            .unwrap_or("list");
        if visibility == "hidden" {
            continue;
        }
        let name = item
            .get("display_name")
            .or_else(|| item.get("name"))
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| slug.to_string());
        let desc = item
            .get("description")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let ctx_k = item
            .get("context_window")
            .and_then(|v| v.as_u64())
            .map(|n| format!("{}k ctx", n / 1000));
        let combined_desc = match (desc, ctx_k) {
            (Some(d), Some(c)) => Some(format!("{} · {}", d, c)),
            (Some(d), None) => Some(d),
            (None, Some(c)) => Some(c),
            (None, None) => None,
        };
        let is_default = configured_default == Some(slug);
        let default_reasoning_effort = item
            .get("default_reasoning_level")
            .or_else(|| item.get("defaultReasoningEffort"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);
        let supported_reasoning_efforts: Vec<String> = item
            .get("supported_reasoning_levels")
            .or_else(|| item.get("supportedReasoningEfforts"))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|opt| {
                        opt.get("effort")
                            .or_else(|| opt.get("reasoningEffort"))
                            .and_then(|v| v.as_str())
                            .or_else(|| opt.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();
        models.push(ModelOption {
            id: slug.to_string(),
            name,
            description: combined_desc,
            is_default,
            supported_reasoning_efforts,
            default_reasoning_effort,
        });
    }
    if models.is_empty() {
        None
    } else {
        Some((models, configured_default.map(|s| s.to_string())))
    }
}

fn preset_codex_models() -> Vec<ModelOption> {
    let astra_efforts = vec![
        "low".into(),
        "medium".into(),
        "high".into(),
        "xhigh".into(),
        "max".into(),
        "ultra".into(),
        "persistent".into(),
    ];
    let standard_efforts = vec![
        "low".into(),
        "medium".into(),
        "high".into(),
        "xhigh".into(),
        "max".into(),
        "ultra".into(),
    ];
    vec![
        ModelOption {
            id: "gpt-6.3-astra".into(),
            name: "GPT-6.3 Astra".into(),
            description: Some("旗舰推理与编码模型（默认 medium）".into()),
            is_default: true,
            supported_reasoning_efforts: astra_efforts,
            default_reasoning_effort: Some("medium".into()),
        },
        ModelOption {
            id: "gpt-6.2-sol".into(),
            name: "GPT-6.2 Sol".into(),
            description: Some("日常高速编码模型".into()),
            is_default: false,
            supported_reasoning_efforts: standard_efforts.clone(),
            default_reasoning_effort: Some("low".into()),
        },
        ModelOption {
            id: "gpt-6.2-astra".into(),
            name: "GPT-6.2 Astra".into(),
            description: Some("上一代旗舰模型".into()),
            is_default: false,
            supported_reasoning_efforts: standard_efforts,
            default_reasoning_effort: Some("low".into()),
        },
    ]
}

fn probe_antigravity_cli_models(
    exe_path: &str,
    cwd: &Path,
) -> Option<(Vec<ModelOption>, Option<String>)> {
    let (program, full_args) = wrap_windows_executable(exe_path, vec!["models".into()]);
    let output = silent_command(&program)
        .args(&full_args)
        .current_dir(cwd)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    parse_antigravity_models_text(&decode_lossy(&output.stdout))
}

fn parse_antigravity_models_text(text: &str) -> Option<(Vec<ModelOption>, Option<String>)> {
    let mut models = Vec::new();
    let mut default_id = None;
    for line in text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let parsed = if let Some((left, right)) = trimmed.split_once('\t') {
            Some((left.trim(), right.trim()))
        } else if let Some((left, right)) = trimmed.split_once(" - ") {
            Some((left.trim(), right.trim()))
        } else if let Some((left, right)) = trimmed.split_once("  ") {
            Some((left.trim(), right.trim()))
        } else if !trimmed.contains(' ') && (trimmed.contains('-') || trimmed.contains('/')) {
            Some((trimmed, trimmed))
        } else {
            None
        };

        let Some((id, label)) = parsed else {
            continue;
        };
        if id.is_empty()
            || id.contains(' ')
            || id.eq_ignore_ascii_case("id")
            || id.eq_ignore_ascii_case("model")
        {
            continue;
        }
        let name = if label.is_empty() {
            id.to_string()
        } else {
            label.to_string()
        };
        let lower_name = name.to_ascii_lowercase();
        let is_default = lower_name.contains("default") || lower_name.contains("current");
        if is_default && default_id.is_none() {
            default_id = Some(id.to_string());
        }
        models.push(ModelOption {
            id: id.to_string(),
            name,
            description: None,
            is_default,
            ..Default::default()
        });
    }
    if models.is_empty() {
        None
    } else {
        Some((models, default_id))
    }
}

fn preset_antigravity_models() -> (Vec<ModelOption>, Option<String>) {
    let mut default_id: Option<String> = None;
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let settings = PathBuf::from(home)
            .join(".gemini")
            .join("antigravity-cli")
            .join("settings.json");
        if let Ok(raw) = fs::read_to_string(settings) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                default_id = val
                    .get("model")
                    .and_then(|m| m.get("name").or(Some(m)))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
        }
    }

    let entries = [
        ("gemini-4-neon-high", "Gemini 4 Neon (High)", "旗舰推理与复杂架构"),
        ("gemini-4-neon-medium", "Gemini 4 Neon (Medium)", "均衡旗舰推理"),
        ("gemini-4-neon-xhigh", "Gemini 4 Neon (Extra High)", "深度推理与高难排查"),
        ("gemini-4-carbon-high", "Gemini 4 Carbon (High)", "前沿高速推理模型"),
        ("gemini-4-hydrogen", "Gemini 4 Hydrogen", "低延迟快速迭代（全计划可用）"),
        ("orchestrator-default", "Orchestrator", "规划与执行协同模型"),
    ];
    let models = entries
        .iter()
        .map(|(id, name, desc)| ModelOption {
            id: (*id).to_string(),
            name: (*name).to_string(),
            description: Some((*desc).to_string()),
            is_default: default_id.as_deref() == Some(*id)
                || (default_id.is_none() && *id == "gemini-4-neon-high"),
            ..Default::default()
        })
        .collect();
    (models, default_id)
}

fn preset_gemini_models() -> (Vec<ModelOption>, Option<String>) {
    let mut default_id: Option<String> = None;
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let settings = PathBuf::from(home).join(".gemini").join("settings.json");
        if let Ok(raw) = fs::read_to_string(settings) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                default_id = val
                    .get("model")
                    .and_then(|m| m.get("name").or(Some(m)))
                    .and_then(|v| v.as_str())
                    .map(|s| s.to_string());
            }
        }
    }

    let entries = [
        ("auto", "Auto (Gemini CLI 默认)", "自动选择最佳可用模型"),
        ("gemini-2.5-pro", "Gemini 2.5 Pro", "复杂架构与长上下文推理"),
        ("gemini-2.5-flash", "Gemini 2.5 Flash", "快速响应与高频任务"),
        ("gemini-3-pro-preview", "Gemini 3 Pro Preview", "下一代旗舰预览版"),
        ("gemini-3-flash-preview", "Gemini 3 Flash Preview", "下一代高速预览版"),
    ];
    let models = entries
        .iter()
        .map(|(id, name, desc)| ModelOption {
            id: (*id).to_string(),
            name: (*name).to_string(),
            description: Some((*desc).to_string()),
            is_default: default_id.as_deref() == Some(*id)
                || (default_id.is_none() && *id == "auto"),
            ..Default::default()
        })
        .collect();
    (models, default_id)
}

fn preset_claude_models() -> (Vec<ModelOption>, Option<String>) {
    let mut default_id: Option<String> = None;
    if let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) {
        let settings = PathBuf::from(&home).join(".claude").join("settings.json");
        if let Ok(raw) = fs::read_to_string(settings) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                if let Some(m) = val.get("model").and_then(|v| v.as_str()) {
                    default_id = Some(m.to_string());
                }
            }
        }
    }
    let entries = [
        ("sonnet", "Claude Sonnet (Alias)", "日常研发推荐"),
        ("opus", "Claude Opus (Alias)", "复杂架构与高难排查"),
        ("haiku", "Claude Haiku (Alias)", "超快轻量任务"),
        ("claude-sonnet-4-6", "Claude Sonnet 4.6", "固定版本"),
        ("claude-opus-4-6", "Claude Opus 4.6", "固定版本"),
    ];
    let models = entries
        .iter()
        .map(|(id, name, desc)| ModelOption {
            id: (*id).to_string(),
            name: (*name).to_string(),
            description: Some((*desc).to_string()),
            is_default: default_id.as_deref() == Some(*id),
            ..Default::default()
        })
        .collect();
    (models, default_id)
}

fn parse_codebuddy_help_models(help_text: &str) -> Option<(Vec<ModelOption>, Option<String>)> {
    let marker = "Currently supported:";
    let idx = help_text.find(marker)?;
    let tail = &help_text[idx + marker.len()..];
    let open = tail.find('(')?;
    let rest = &tail[open + 1..];
    let close = rest.find(')')?;
    let list_raw = &rest[..close];

    let mut seen = HashSet::new();
    let mut models = Vec::new();
    for part in list_raw.split(',') {
        let id = part.split_whitespace().collect::<Vec<_>>().join("");
        if id.is_empty() || !seen.insert(id.clone()) {
            continue;
        }
        let desc = match id.as_str() {
            "default-model" => Some("默认模型别名".to_string()),
            "fast-model" => Some("快速轻量别名".to_string()),
            "balanced-model" => Some("均衡推荐别名".to_string()),
            "primary-model" => Some("主力开发别名".to_string()),
            "deep-model" => Some("深度推理别名".to_string()),
            _ => None,
        };
        let is_default = id == "default-model";
        models.push(ModelOption {
            name: id.clone(),
            id,
            description: desc,
            is_default,
            ..Default::default()
        });
    }
    if models.is_empty() {
        return None;
    }
    let default_id = models
        .iter()
        .find(|m| m.is_default)
        .or_else(|| models.first())
        .map(|m| m.id.clone());
    Some((models, default_id))
}

fn probe_codebuddy_help_models(exe_path: &str) -> Option<(Vec<ModelOption>, Option<String>)> {
    let (program, args) = wrap_windows_executable(exe_path, vec!["--help".to_string()]);
    let out = silent_command(&program).args(&args).output().ok()?;
    let combined = format!(
        "{}\n{}",
        decode_lossy(&out.stdout),
        decode_lossy(&out.stderr)
    );
    parse_codebuddy_help_models(&combined)
}

fn preset_codebuddy_models() -> (Vec<ModelOption>, Option<String>) {
    let entries = [
        ("default-model", "default-model", "默认模型别名"),
        ("primary-model", "primary-model", "主力开发别名"),
        ("balanced-model", "balanced-model", "均衡推荐别名"),
        ("deep-model", "deep-model", "深度推理别名"),
        ("fast-model", "fast-model", "快速轻量别名"),
        ("gpt-5.6-sol", "gpt-5.6-sol", "GPT 5.6 Sol"),
        ("glm-5.3", "glm-5.3", "GLM 5.3"),
        ("kimi-k3", "kimi-k3", "Kimi K3"),
        ("hy4-preview", "hy4-preview", "Hunyuan 4 Preview"),
    ];
    let models = entries
        .iter()
        .map(|(id, name, desc)| ModelOption {
            id: (*id).to_string(),
            name: (*name).to_string(),
            description: Some((*desc).to_string()),
            is_default: *id == "default-model",
            ..Default::default()
        })
        .collect();
    (models, Some("default-model".to_string()))
}

// ==================== SSH Remote Agent Support ====================

fn normalize_ssh_config(ssh: Option<SshTargetConfig>) -> Option<SshTargetConfig> {
    let cfg = ssh?;
    let host = cfg.host.trim().to_string();
    let user = cfg.user.trim().to_string();
    let identity_file = cfg.identity_file.trim().to_string();
    let remote_cwd = cfg.remote_cwd.trim().to_string();
    let port = cfg.port.filter(|&p| p > 0);
    if !cfg.enabled && host.is_empty() && user.is_empty() && identity_file.is_empty() && remote_cwd.is_empty() {
        return None;
    }
    Some(SshTargetConfig {
        enabled: cfg.enabled,
        host,
        user,
        port,
        identity_file,
        remote_cwd,
    })
}

fn active_ssh(ssh: Option<&SshTargetConfig>) -> Option<&SshTargetConfig> {
    ssh.filter(|cfg| cfg.enabled && !cfg.host.trim().is_empty())
}

fn ssh_target_spec(ssh: &SshTargetConfig) -> String {
    let host = ssh.host.trim();
    let user = ssh.user.trim();
    if user.is_empty() || host.contains('@') {
        host.to_string()
    } else {
        format!("{}@{}", user, host)
    }
}

fn ssh_target_display(ssh: &SshTargetConfig) -> String {
    let target = ssh_target_spec(ssh);
    match ssh.port {
        Some(p) if p != 22 => format!("{}:{}", target, p),
        _ => target,
    }
}

fn ssh_cache_key(ssh: &SshTargetConfig) -> String {
    format!(
        "ssh:{}|p:{:?}|i:{}|cwd:{}",
        ssh_target_spec(ssh),
        ssh.port,
        ssh.identity_file.trim(),
        ssh.remote_cwd.trim()
    )
}

fn sh_escape(s: &str) -> String {
    if s.is_empty() {
        return "''".to_string();
    }
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for ch in s.chars() {
        if ch == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(ch);
        }
    }
    out.push('\'');
    out
}

fn sh_cd_snippet(remote_cwd: &str) -> String {
    let dir = remote_cwd.trim();
    if dir.is_empty() {
        return String::new();
    }
    let expr = if dir == "~" {
        "\"$HOME\"".to_string()
    } else if let Some(rest) = dir.strip_prefix("~/") {
        format!("\"$HOME/\"{}", sh_escape(rest))
    } else {
        sh_escape(dir)
    };
    format!(
        "cd {} || {{ echo \"Remote working directory not found: {}\" >&2; exit 127; }}",
        expr,
        dir.replace('"', "'")
    )
}

fn remote_path_bootstrap() -> &'static str {
    "export PATH=\"$HOME/.local/bin:$HOME/.cargo/bin:$HOME/.npm-global/bin:$HOME/bin:/usr/local/bin:$PATH\"; \
     for _d in \"$HOME/.nvm/versions/node\"/*/bin \"$HOME/.volta/bin\" \"$HOME/.cursor-agent\" \"$HOME/.opencode/bin\"; do \
       [ -d \"$_d\" ] && PATH=\"$_d:$PATH\"; \
     done"
}

fn remote_cli_candidates(
    provider: &AgentProvider,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Vec<String> {
    resolved_cli_candidates(provider, runtimes_cfg)
}

fn build_remote_cli_resolver(
    provider: &AgentProvider,
    custom_command: &str,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Result<String, String> {
    if *provider == AgentProvider::Custom {
        let trimmed = custom_command.trim();
        if trimmed.is_empty() {
            return Err("自定义 SSH Agent 未配置远程 CLI 命令".into());
        }
        let parts = split_shell_args(trimmed);
        let Some((first, _)) = parts.split_first() else {
            return Err("自定义 SSH Agent 命令为空".into());
        };
        return Ok(format!("_CLI=$(command -v {} 2>/dev/null || true)", sh_escape(first)));
    }
    let candidates = remote_cli_candidates(provider, runtimes_cfg);
    let checks: Vec<String> = candidates
        .iter()
        .map(|c| format!("command -v {} 2>/dev/null", sh_escape(c)))
        .collect();
    Ok(format!("_CLI=$({} | head -n 1)", checks.join(" || ")))
}

fn build_ssh_base_args(ssh: &SshTargetConfig) -> Vec<String> {
    let mut args = vec![
        "-T".to_string(),
        "-o".to_string(),
        "BatchMode=yes".to_string(),
        "-o".to_string(),
        "ConnectTimeout=10".to_string(),
        "-o".to_string(),
        "ServerAliveInterval=15".to_string(),
        "-o".to_string(),
        "ServerAliveCountMax=3".to_string(),
        "-o".to_string(),
        "StrictHostKeyChecking=accept-new".to_string(),
        "-o".to_string(),
        "LogLevel=ERROR".to_string(),
    ];
    if let Some(port) = ssh.port.filter(|&p| p > 0) {
        args.push("-p".to_string());
        args.push(port.to_string());
    }
    let key = ssh.identity_file.trim();
    if !key.is_empty() {
        args.push("-i".to_string());
        args.push(key.to_string());
    }
    args.push(ssh_target_spec(ssh));
    args
}

fn resolve_local_ssh_exe() -> String {
    resolve_cli_on_machine("ssh").unwrap_or_else(|| "ssh".to_string())
}

fn run_ssh_capture(ssh: &SshTargetConfig, remote_script: &str) -> Result<std::process::Output, String> {
    let ssh_exe = resolve_local_ssh_exe();
    let mut args = build_ssh_base_args(ssh);
    args.push(remote_script.to_string());
    silent_command(&ssh_exe)
        .args(&args)
        .output()
        .map_err(|e| format!("无法启动本地 ssh 客户端 ({}): {}", ssh_exe, e))
}

fn build_remote_cli_invocation(
    agent: &AgentProfile,
    ssh: &SshTargetConfig,
    resume_session_id: Option<&str>,
    remote_image_paths: &[String],
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Result<(Vec<String>, String, String, StreamProtocol), String> {
    let extra = split_shell_args(&agent.extra_args);
    let mut setup_parts: Vec<String> = vec![remote_path_bootstrap().to_string()];

    let cd_snip = sh_cd_snippet(&ssh.remote_cwd);
    if !cd_snip.is_empty() {
        setup_parts.push(cd_snip);
    }

    let (cli_preview, cli_cmd, stream_protocol) = match agent.provider {
        AgentProvider::Custom => {
            let custom = agent.custom_command.trim();
            if custom.is_empty() {
                return Err("自定义 SSH Agent 未配置远程 CLI 命令".into());
            }
            let mut parts = split_shell_args(custom);
            parts.extend(extra);
            let escaped: Vec<String> = parts.iter().map(|p| sh_escape(p)).collect();
            (
                format!("{} (stdin prompt)", custom),
                escaped.join(" "),
                StreamProtocol::PlainText,
            )
        }
        _ => {
            let resolver =
                build_remote_cli_resolver(&agent.provider, &agent.custom_command, runtimes_cfg)?;
            let missing_msg = format!(
                "Remote CLI not found for {:?} (tried: {})",
                agent.provider,
                remote_cli_candidates(&agent.provider, runtimes_cfg).join(", ")
            );
            setup_parts.push(resolver);
            setup_parts.push(format!(
                "[ -n \"$_CLI\" ] || {{ echo {} >&2; exit 127; }}",
                sh_escape(&missing_msg)
            ));

            let cli_images: &[String] = if agent.provider == AgentProvider::Codex {
                remote_image_paths
            } else {
                &[]
            };
            let (cli_args, preview_base, protocol) =
                build_standard_provider_args(agent, extra, resume_session_id, cli_images);
            let escaped_args: Vec<String> = cli_args.iter().map(|a| sh_escape(a)).collect();
            (
                preview_base,
                format!("\"$_CLI\" {}", escaped_args.join(" ")),
                protocol,
            )
        }
    };

    Ok((setup_parts, cli_cmd, cli_preview, stream_protocol))
}

fn build_ssh_provider_command(
    agent: &AgentProfile,
    ssh: &SshTargetConfig,
    prompt: &str,
    resume_session_id: Option<&str>,
    remote_image_paths: &[String],
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Result<ProviderCommandSpec, String> {
    let (mut script_parts, cli_cmd, cli_preview, stream_protocol) = build_remote_cli_invocation(
        agent,
        ssh,
        resume_session_id,
        remote_image_paths,
        runtimes_cfg,
    )?;
    script_parts.push(format!("exec {}", cli_cmd));
    let remote_script = script_parts.join("; ");

    let ssh_exe = resolve_local_ssh_exe();
    let mut ssh_args = build_ssh_base_args(ssh);
    ssh_args.push(remote_script);

    Ok(ProviderCommandSpec {
        preview: format!("ssh {} :: {}", ssh_target_display(ssh), cli_preview),
        program: ssh_exe,
        args: ssh_args,
        stdin_payload: Some(prompt.to_string()),
        stream_protocol,
    })
}

/// Uploads local image attachments to `$HOME/<remote_dir>/attachments/` over the existing SSH
/// connection and returns their resolved absolute paths on the remote host.
fn upload_images_to_remote(
    ssh: &SshTargetConfig,
    remote_dir: &str,
    local_image_paths: &[String],
) -> Vec<String> {
    if local_image_paths.is_empty() {
        return Vec::new();
    }
    let ssh_exe = resolve_local_ssh_exe();
    let mut remote_paths = Vec::new();
    for (idx, local) in local_image_paths.iter().enumerate() {
        let Ok(bytes) = fs::read(local) else {
            continue;
        };
        let fname = Path::new(local)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.to_string())
            .unwrap_or_else(|| format!("image-{}.png", idx + 1));
        let remote_rel = format!("{}/attachments/{}", remote_dir, fname);
        let script = format!(
            "RFILE=\"$HOME/\"{rel}; mkdir -p \"$(dirname \"$RFILE\")\" && cat > \"$RFILE\" && printf '%s\\n' \"$RFILE\"",
            rel = sh_escape(&remote_rel)
        );
        let mut ssh_args = build_ssh_base_args(ssh);
        ssh_args.push(script);
        let Ok(mut child) = silent_command(&ssh_exe)
            .args(&ssh_args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
        else {
            continue;
        };
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&bytes);
            let _ = stdin.flush();
        }
        if let Ok(out) = child.wait_with_output() {
            if out.status.success() {
                let resolved = decode_lossy(&out.stdout).trim().to_string();
                if !resolved.is_empty() {
                    remote_paths.push(resolved);
                }
            }
        }
    }
    remote_paths
}

/// Builds a self-contained POSIX shell launch script that writes stdin into `$HOME/<remote_dir>/prompt.txt`,
/// creates `$HOME/<remote_dir>/run.sh`, starts it completely detached via `setsid`/`nohup`, and immediately
/// prints `LAUNCHED:<pid>` so closing/shutting down the local machine never interrupts the remote agent.
fn build_detached_remote_launch_script(
    agent: &AgentProfile,
    ssh: &SshTargetConfig,
    remote_dir: &str,
    resume_session_id: Option<&str>,
    remote_image_paths: &[String],
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Result<(String, String, StreamProtocol), String> {
    let (setup_parts, cli_cmd, cli_preview, stream_protocol) = build_remote_cli_invocation(
        agent,
        ssh,
        resume_session_id,
        remote_image_paths,
        runtimes_cfg,
    )?;
    let setup_block = setup_parts.join("\n");
    let rdir_expr = format!("\"$HOME/\"{}", sh_escape(remote_dir));
    let parent_runs_dir = remote_dir
        .split('/')
        .next()
        .filter(|s| !s.is_empty())
        .unwrap_or(".megacook-runs");
    let parent_runs_expr = format!("\"$HOME/\"{}", sh_escape(parent_runs_dir));

    let script = format!(
        "set -e\n\
         RDIR={rdir}\n\
         mkdir -p \"$RDIR\"\n\
         find {runs_root} -mindepth 1 -maxdepth 1 -type d -mtime +7 -exec rm -rf {{}} + 2>/dev/null || true\n\
         cat > \"$RDIR/prompt.txt\"\n\
         : > \"$RDIR/stdout.log\"\n\
         : > \"$RDIR/stderr.log\"\n\
         rm -f \"$RDIR/exit_code\" \"$RDIR/exit_code.tmp\" \"$RDIR/pid\" \"$RDIR/pgid\"\n\
         cat > \"$RDIR/run.sh\" << '__MEGACOOK_RUN_EOF__'\n\
         #!/bin/sh\n\
         RDIR=\"$1\"\n\
         echo $$ > \"$RDIR/pgid\"\n\
         (\n\
         {setup}\n\
         {cli} < \"$RDIR/prompt.txt\"\n\
         ) >> \"$RDIR/stdout.log\" 2>> \"$RDIR/stderr.log\"\n\
         _RC=$?\n\
         printf '%s\\n' \"$_RC\" > \"$RDIR/exit_code.tmp\"\n\
         mv \"$RDIR/exit_code.tmp\" \"$RDIR/exit_code\"\n\
         exit \"$_RC\"\n\
         __MEGACOOK_RUN_EOF__\n\
         chmod +x \"$RDIR/run.sh\"\n\
         if command -v setsid >/dev/null 2>&1; then\n\
           nohup setsid sh \"$RDIR/run.sh\" \"$RDIR\" </dev/null >/dev/null 2>&1 &\n\
         else\n\
           nohup sh \"$RDIR/run.sh\" \"$RDIR\" </dev/null >/dev/null 2>&1 &\n\
         fi\n\
         _PID=$!\n\
         printf '%s\\n' \"$_PID\" > \"$RDIR/pid\"\n\
         printf 'LAUNCHED:%s\\n' \"$_PID\"\n",
        rdir = rdir_expr,
        runs_root = parent_runs_expr,
        setup = setup_block,
        cli = cli_cmd,
    );

    Ok((
        script,
        format!("ssh {} [detached] :: {}", ssh_target_display(ssh), cli_preview),
        stream_protocol,
    ))
}

/// Builds a binary-safe POSIX shell watcher script that streams newly appended bytes from
/// `$HOME/<remote_dir>/stdout.log` and `stderr.log` starting at `(stdout_offset, stderr_offset)`.
/// Frames are encoded as `O:<len>\n<len raw bytes>` and `E:<len>\n<len raw bytes>`, capped at 256 KiB
/// per frame, followed by `DONE:<exit_code>`, `DEAD`, or `MISSING`.
fn build_detached_remote_watch_script(
    remote_dir: &str,
    stdout_offset: u64,
    stderr_offset: u64,
) -> String {
    let rdir_expr = format!("\"$HOME/\"{}", sh_escape(remote_dir));
    format!(
        "RDIR={rdir}\n\
         if [ ! -d \"$RDIR\" ]; then\n\
           printf 'MISSING\\n'\n\
           exit 0\n\
         fi\n\
         O={o_off}\n\
         E={e_off}\n\
         _flush_once() {{\n\
           _any=1\n\
           if [ -f \"$RDIR/stdout.log\" ]; then\n\
             _sz=$(wc -c < \"$RDIR/stdout.log\" 2>/dev/null | tr -d '[:space:]')\n\
             if [ -n \"$_sz\" ] && [ \"$_sz\" -gt \"$O\" ]; then\n\
               _d=$((_sz - O))\n\
               if [ \"$_d\" -gt 262144 ]; then _d=262144; fi\n\
               printf 'O:%s\\n' \"$_d\"\n\
               tail -c +$((O + 1)) \"$RDIR/stdout.log\" | head -c \"$_d\"\n\
               O=$((O + _d))\n\
               _any=0\n\
             fi\n\
           fi\n\
           if [ -f \"$RDIR/stderr.log\" ]; then\n\
             _sz=$(wc -c < \"$RDIR/stderr.log\" 2>/dev/null | tr -d '[:space:]')\n\
             if [ -n \"$_sz\" ] && [ \"$_sz\" -gt \"$E\" ]; then\n\
               _d=$((_sz - E))\n\
               if [ \"$_d\" -gt 262144 ]; then _d=262144; fi\n\
               printf 'E:%s\\n' \"$_d\"\n\
               tail -c +$((E + 1)) \"$RDIR/stderr.log\" | head -c \"$_d\"\n\
               E=$((E + _d))\n\
               _any=0\n\
             fi\n\
           fi\n\
           return $_any\n\
         }}\n\
         _drain() {{\n\
           while _flush_once; do :; done\n\
         }}\n\
         while true; do\n\
           _drain\n\
           if [ -f \"$RDIR/exit_code\" ]; then\n\
             _drain\n\
             _rc=$(cat \"$RDIR/exit_code\" 2>/dev/null | tr -d '[:space:]')\n\
             printf 'DONE:%s\\n' \"${{_rc:-0}}\"\n\
             exit 0\n\
           fi\n\
           _pid=$(cat \"$RDIR/pid\" 2>/dev/null | tr -d '[:space:]')\n\
           if [ -n \"$_pid\" ] && ! kill -0 \"$_pid\" 2>/dev/null; then\n\
             sleep 0.3 2>/dev/null || sleep 1\n\
             _drain\n\
             if [ -f \"$RDIR/exit_code\" ]; then\n\
               _rc=$(cat \"$RDIR/exit_code\" 2>/dev/null | tr -d '[:space:]')\n\
               printf 'DONE:%s\\n' \"${{_rc:-0}}\"\n\
             else\n\
               printf 'DEAD\\n'\n\
             fi\n\
             exit 0\n\
           fi\n\
           sleep 0.5 2>/dev/null || sleep 1\n\
         done\n",
        rdir = rdir_expr,
        o_off = stdout_offset,
        e_off = stderr_offset,
    )
}

#[derive(Debug, PartialEq, Eq)]
enum DetachedWatchOutcome {
    Finished(i32),
    Dead,
    Missing,
    Disconnected,
}

/// Parses the binary-safe `O:<N>` / `E:<N>` / `DONE:<rc>` / `DEAD` / `MISSING` framing emitted by
/// `build_detached_remote_watch_script`. Advances `stdout_offset` / `stderr_offset` strictly on
/// newline boundaries so an interrupted SSH stream resumes mid-line without corrupting JSONL lines.
fn consume_detached_watch_stream<R, F>(
    reader: &mut R,
    stdout_offset: &mut u64,
    stderr_offset: &mut u64,
    mut on_line: F,
) -> DetachedWatchOutcome
where
    R: BufRead,
    F: FnMut(&str, String, u64, u64),
{
    let mut stdout_pending: Vec<u8> = Vec::new();
    let mut stderr_pending: Vec<u8> = Vec::new();
    let mut header = String::new();

    let flush_complete_lines = |pending: &mut Vec<u8>,
                                stream: &str,
                                this_off: &mut u64,
                                other_off: u64,
                                cb: &mut F| {
        while let Some(pos) = pending.iter().position(|&b| b == b'\n') {
            let consumed = pos + 1;
            let raw_line: Vec<u8> = pending.drain(..consumed).collect();
            *this_off = this_off.saturating_add(consumed as u64);
            let mut text = decode_lossy(&raw_line);
            if text.ends_with('\n') {
                text.pop();
            }
            if text.ends_with('\r') {
                text.pop();
            }
            if stream == "stdout" {
                cb("stdout", text, *this_off, other_off);
            } else {
                cb("stderr", text, other_off, *this_off);
            }
        }
    };

    let flush_tail = |pending: &mut Vec<u8>,
                      stream: &str,
                      this_off: &mut u64,
                      other_off: u64,
                      cb: &mut F| {
        if pending.is_empty() {
            return;
        }
        let consumed = pending.len();
        let raw_tail = std::mem::take(pending);
        *this_off = this_off.saturating_add(consumed as u64);
        let mut text = decode_lossy(&raw_tail);
        if text.ends_with('\r') {
            text.pop();
        }
        if stream == "stdout" {
            cb("stdout", text, *this_off, other_off);
        } else {
            cb("stderr", text, other_off, *this_off);
        }
    };

    loop {
        header.clear();
        match reader.read_line(&mut header) {
            Ok(0) => return DetachedWatchOutcome::Disconnected,
            Err(_) => return DetachedWatchOutcome::Disconnected,
            Ok(_) => {}
        }
        let trimmed = header.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(len_str) = trimmed.strip_prefix("O:") {
            let Ok(len) = len_str.parse::<usize>() else {
                continue;
            };
            let mut buf = vec![0u8; len];
            if reader.read_exact(&mut buf).is_err() {
                return DetachedWatchOutcome::Disconnected;
            }
            stdout_pending.extend_from_slice(&buf);
            flush_complete_lines(
                &mut stdout_pending,
                "stdout",
                stdout_offset,
                *stderr_offset,
                &mut on_line,
            );
        } else if let Some(len_str) = trimmed.strip_prefix("E:") {
            let Ok(len) = len_str.parse::<usize>() else {
                continue;
            };
            let mut buf = vec![0u8; len];
            if reader.read_exact(&mut buf).is_err() {
                return DetachedWatchOutcome::Disconnected;
            }
            stderr_pending.extend_from_slice(&buf);
            flush_complete_lines(
                &mut stderr_pending,
                "stderr",
                stderr_offset,
                *stdout_offset,
                &mut on_line,
            );
        } else if let Some(code_str) = trimmed.strip_prefix("DONE:") {
            flush_tail(
                &mut stdout_pending,
                "stdout",
                stdout_offset,
                *stderr_offset,
                &mut on_line,
            );
            flush_tail(
                &mut stderr_pending,
                "stderr",
                stderr_offset,
                *stdout_offset,
                &mut on_line,
            );
            let code = code_str.trim().parse::<i32>().unwrap_or(0);
            return DetachedWatchOutcome::Finished(code);
        } else if trimmed == "DEAD" {
            flush_tail(
                &mut stdout_pending,
                "stdout",
                stdout_offset,
                *stderr_offset,
                &mut on_line,
            );
            flush_tail(
                &mut stderr_pending,
                "stderr",
                stderr_offset,
                *stdout_offset,
                &mut on_line,
            );
            return DetachedWatchOutcome::Dead;
        } else if trimmed == "MISSING" {
            return DetachedWatchOutcome::Missing;
        }
    }
}

fn kill_detached_remote_run(ssh: &SshTargetConfig, remote_dir: &str) {
    let rdir_expr = format!("\"$HOME/\"{}", sh_escape(remote_dir));
    let script = format!(
        "RDIR={rdir}\n\
         _pgid=$(cat \"$RDIR/pgid\" 2>/dev/null | tr -d '[:space:]')\n\
         _pid=$(cat \"$RDIR/pid\" 2>/dev/null | tr -d '[:space:]')\n\
         if [ -n \"$_pgid\" ]; then\n\
           kill -TERM -\"$_pgid\" 2>/dev/null || kill -TERM \"$_pgid\" 2>/dev/null || true\n\
         fi\n\
         if [ -n \"$_pid\" ]; then\n\
           kill -TERM \"$_pid\" 2>/dev/null || true\n\
         fi\n\
         sleep 1\n\
         if [ -n \"$_pgid\" ]; then\n\
           kill -KILL -\"$_pgid\" 2>/dev/null || kill -KILL \"$_pgid\" 2>/dev/null || true\n\
         fi\n\
         if [ -n \"$_pid\" ]; then\n\
           kill -KILL \"$_pid\" 2>/dev/null || true\n\
         fi\n",
        rdir = rdir_expr,
    );
    let _ = run_ssh_capture(ssh, &script);
}

#[allow(clippy::too_many_arguments)]
fn run_detached_remote_attempt(
    manager: &AdeManager,
    app: &AppHandle,
    ssh: &SshTargetConfig,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    remote_dir: &str,
    seq: &mut u64,
    prompt: &str,
    image_paths: &[String],
    resume_session_id: Option<&str>,
    before_snapshot_raw: Option<String>,
    cancel_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
    remote_kill_slot: &Arc<Mutex<Option<(SshTargetConfig, String)>>>,
) -> (AgentRunStatus, Option<i32>, Vec<String>) {
    let remote_images = upload_images_to_remote(ssh, remote_dir, image_paths);
    if !remote_images.is_empty() {
        push_agent_log(
            manager,
            app,
            run_id,
            seq,
            "system",
            format!("  🖼 已同步 {} 张附带图片至远端会话目录", remote_images.len()),
        );
    }
    let effective_prompt = if agent.provider == AgentProvider::Codex {
        prompt.to_string()
    } else {
        append_image_paths_to_prompt(prompt, &remote_images)
    };
    let runtimes_cfg = manager.project_config().runtimes;
    let (launch_script, preview, protocol) =
        match build_detached_remote_launch_script(
            agent,
            ssh,
            remote_dir,
            resume_session_id,
            &remote_images,
            &runtimes_cfg,
        ) {
            Ok(v) => v,
            Err(err) => {
                push_agent_log(manager, app, run_id, seq, "stderr", format!("✖ {}", err));
                return (AgentRunStatus::Failed, Some(-1), Vec::new());
            }
        };

    push_agent_log(
        manager,
        app,
        run_id,
        seq,
        "system",
        format!("  命令: {}", preview),
    );

    let ssh_exe = resolve_local_ssh_exe();
    let mut ssh_args = build_ssh_base_args(ssh);
    ssh_args.push(launch_script);

    let mut child = match silent_command(&ssh_exe)
        .args(&ssh_args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(err) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "stderr",
                format!("✖ 启动 SSH 脱管任务失败 ({}): {}", ssh_exe, err),
            );
            return (AgentRunStatus::Failed, Some(-1), Vec::new());
        }
    };

    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(effective_prompt.as_bytes());
        let _ = stdin.flush();
    }

    let launch_out = match child.wait_with_output() {
        Ok(o) => o,
        Err(err) => {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "stderr",
                format!("✖ 等待 SSH 脱管启动结果失败: {}", err),
            );
            return (AgentRunStatus::Failed, Some(-1), Vec::new());
        }
    };

    let launch_stdout = decode_lossy(&launch_out.stdout);
    let launch_stderr = decode_lossy(&launch_out.stderr);
    let launched_pid = launch_stdout
        .lines()
        .find_map(|l| l.trim().strip_prefix("LAUNCHED:").map(|p| p.trim().to_string()));

    if !launch_out.status.success() || launched_pid.is_none() {
        let detail = launch_stderr.trim();
        push_agent_log(
            manager,
            app,
            run_id,
            seq,
            "stderr",
            format!(
                "✖ 远端脱管启动失败 (exit {:?}){}",
                launch_out.status.code(),
                if detail.is_empty() {
                    String::new()
                } else {
                    format!(": {}", detail)
                }
            ),
        );
        return (AgentRunStatus::Failed, launch_out.status.code(), Vec::new());
    }

    if let Ok(mut guard) = remote_kill_slot.lock() {
        *guard = Some((ssh.clone(), remote_dir.to_string()));
    }

    // Persist detached run metadata immediately so even an instant PC crash/shutdown can recover it!
    if let Ok(mut st) = manager.state.lock() {
        if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            r.remote_detached = Some(RemoteDetachedRun {
                ssh: ssh.clone(),
                remote_dir: remote_dir.to_string(),
                stream_protocol: protocol.as_str().to_string(),
                stdout_byte_offset: 0,
                stderr_byte_offset: 0,
                before_snapshot_raw,
            });
            let _ = save_persisted(&manager.state_path, &st);
        }
    }
    manager.emit_snapshot(app);

    if let Some(pid_str) = launched_pid {
        push_agent_log(
            manager,
            app,
            run_id,
            seq,
            "system",
            format!("  ☁ 已在远端后台启动 (PID {}, 目录 ~/{})", pid_str, remote_dir),
        );
    }

    monitor_detached_remote_run(
        manager,
        app,
        ssh,
        remote_dir,
        issue_id,
        agent,
        run_id,
        seq,
        protocol,
        0,
        0,
        cancel_flag,
        pid_slot,
    )
}

fn persist_detached_offsets(manager: &AdeManager, run_id: &str, stdout_off: u64, stderr_off: u64) {
    if let Ok(mut st) = manager.state.lock() {
        if let Some(r) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            if let Some(ref mut d) = r.remote_detached {
                d.stdout_byte_offset = stdout_off;
                d.stderr_byte_offset = stderr_off;
            }
        }
        let _ = save_persisted(&manager.state_path, &st);
    }
}

#[allow(clippy::too_many_arguments)]
fn monitor_detached_remote_run(
    manager: &AdeManager,
    app: &AppHandle,
    ssh: &SshTargetConfig,
    remote_dir: &str,
    issue_id: &str,
    agent: &AgentProfile,
    run_id: &str,
    seq: &mut u64,
    protocol: StreamProtocol,
    initial_stdout_offset: u64,
    initial_stderr_offset: u64,
    cancel_flag: &Arc<AtomicBool>,
    pid_slot: &Arc<Mutex<Option<u32>>>,
) -> (AgentRunStatus, Option<i32>, Vec<String>) {
    let mut stdout_offset = initial_stdout_offset;
    let mut stderr_offset = initial_stderr_offset;
    let mut stdout_capture: Vec<String> = Vec::new();
    let mut decoder = StreamLineDecoder::new(protocol);
    let mut last_persisted_ms = now_ms();
    let mut dirty_since_persist = false;
    let mut reconnect_attempts: u32 = 0;
    let mut logged_disconnect = false;

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            persist_detached_offsets(manager, run_id, stdout_offset, stderr_offset);
            return (AgentRunStatus::Cancelled, None, stdout_capture);
        }

        let watch_script =
            build_detached_remote_watch_script(remote_dir, stdout_offset, stderr_offset);
        let ssh_exe = resolve_local_ssh_exe();
        let mut ssh_args = build_ssh_base_args(ssh);
        ssh_args.push(watch_script);

        let child_res = silent_command(&ssh_exe)
            .args(&ssh_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();

        let mut child = match child_res {
            Ok(c) => c,
            Err(err) => {
                if !logged_disconnect {
                    push_agent_log(
                        manager,
                        app,
                        run_id,
                        seq,
                        "system",
                        format!("↻ 无法连接远端同步进程 ({})，将在后台自动重试…", err),
                    );
                    logged_disconnect = true;
                }
                reconnect_attempts = reconnect_attempts.saturating_add(1);
                let wait_secs = match reconnect_attempts {
                    1 => 3,
                    2 => 5,
                    3 => 10,
                    _ => 15,
                };
                for _ in 0..(wait_secs * 5) {
                    if cancel_flag.load(Ordering::SeqCst) {
                        return (AgentRunStatus::Cancelled, None, stdout_capture);
                    }
                    thread::sleep(std::time::Duration::from_millis(200));
                }
                continue;
            }
        };

        if let Ok(mut guard) = pid_slot.lock() {
            *guard = Some(child.id());
        }

        let outcome = if let Some(stdout) = child.stdout.take() {
            let mut reader = BufReader::new(stdout);
            consume_detached_watch_stream(
                &mut reader,
                &mut stdout_offset,
                &mut stderr_offset,
                |stream, line, new_o, new_e| {
                    reconnect_attempts = 0;
                    logged_disconnect = false;
                    dirty_since_persist = true;
                    if stream == "stdout" {
                        let decoded = decoder.decode_line(&line);
                        if let Some(ref sid) = decoded.session_id {
                            record_captured_session(manager, issue_id, agent, run_id, sid);
                        }
                        for (emit_stream, emit_line) in decoded.lines {
                            if emit_stream == "stdout" {
                                stdout_capture.push(emit_line.clone());
                            }
                            push_agent_log(manager, app, run_id, seq, emit_stream, emit_line);
                        }
                    } else if !line.trim().is_empty() {
                        push_agent_log(manager, app, run_id, seq, "stderr", line);
                    }

                    let now = now_ms();
                    if now.saturating_sub(last_persisted_ms) >= 4000 {
                        persist_detached_offsets(manager, run_id, new_o, new_e);
                        last_persisted_ms = now;
                        dirty_since_persist = false;
                    }
                },
            )
        } else {
            DetachedWatchOutcome::Disconnected
        };

        let _ = child.wait();
        if let Ok(mut guard) = pid_slot.lock() {
            *guard = None;
        }

        if dirty_since_persist {
            persist_detached_offsets(manager, run_id, stdout_offset, stderr_offset);
            last_persisted_ms = now_ms();
            dirty_since_persist = false;
        }

        if cancel_flag.load(Ordering::SeqCst) {
            push_agent_log(
                manager,
                app,
                run_id,
                seq,
                "system",
                "■ 已由用户中止远端 Agent 执行".into(),
            );
            return (AgentRunStatus::Cancelled, None, stdout_capture);
        }

        match outcome {
            DetachedWatchOutcome::Finished(code) => {
                let tail = decoder.finish();
                if let Some(ref sid) = tail.session_id {
                    record_captured_session(manager, issue_id, agent, run_id, sid);
                }
                for (emit_stream, emit_line) in tail.lines {
                    if emit_stream == "stdout" {
                        stdout_capture.push(emit_line.clone());
                    }
                    push_agent_log(manager, app, run_id, seq, emit_stream, emit_line);
                }
                persist_detached_offsets(manager, run_id, stdout_offset, stderr_offset);
                let status = if code == 0 {
                    push_agent_log(
                        manager,
                        app,
                        run_id,
                        seq,
                        "system",
                        "✓ 远端 Agent 执行完成 (exit 0)".into(),
                    );
                    AgentRunStatus::Succeeded
                } else {
                    push_agent_log(
                        manager,
                        app,
                        run_id,
                        seq,
                        "stderr",
                        format!("✖ 远端 Agent 非零退出 (exit {})", code),
                    );
                    AgentRunStatus::Failed
                };
                return (status, Some(code), stdout_capture);
            }
            DetachedWatchOutcome::Dead => {
                let tail = decoder.finish();
                if let Some(ref sid) = tail.session_id {
                    record_captured_session(manager, issue_id, agent, run_id, sid);
                }
                for (emit_stream, emit_line) in tail.lines {
                    if emit_stream == "stdout" {
                        stdout_capture.push(emit_line.clone());
                    }
                    push_agent_log(manager, app, run_id, seq, emit_stream, emit_line);
                }
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "stderr",
                    "✖ 远端进程已异常终止（可能因远端机器重启或 OOM）".into(),
                );
                return (AgentRunStatus::Failed, None, stdout_capture);
            }
            DetachedWatchOutcome::Missing => {
                push_agent_log(
                    manager,
                    app,
                    run_id,
                    seq,
                    "stderr",
                    format!("✖ 远端任务目录 ~/{} 不存在，无法恢复输出", remote_dir),
                );
                return (AgentRunStatus::Failed, None, stdout_capture);
            }
            DetachedWatchOutcome::Disconnected => {
                if !logged_disconnect {
                    push_agent_log(
                        manager,
                        app,
                        run_id,
                        seq,
                        "system",
                        "↻ SSH 监听连接暂时中断，远端任务仍在后台运行，正在自动重连…".into(),
                    );
                    logged_disconnect = true;
                }
                reconnect_attempts = reconnect_attempts.saturating_add(1);
                let wait_secs = match reconnect_attempts {
                    1 => 3,
                    2 => 5,
                    3 => 10,
                    _ => 15,
                };
                for _ in 0..(wait_secs * 5) {
                    if cancel_flag.load(Ordering::SeqCst) {
                        return (AgentRunStatus::Cancelled, None, stdout_capture);
                    }
                    thread::sleep(std::time::Duration::from_millis(200));
                }
            }
        }
    }
}

fn capture_remote_worktree_snapshot_raw(ssh: &SshTargetConfig) -> Option<String> {
    let cd_snip = sh_cd_snippet(&ssh.remote_cwd);
    let mut script = String::new();
    if !cd_snip.is_empty() {
        script.push_str(&cd_snip);
        script.push_str("; ");
    }
    // Single portable POSIX shell script using git built-ins only (`git hash-object` works on Linux/macOS/WSL)
    script.push_str(
        "git rev-parse --is-inside-work-tree >/dev/null 2>&1 || exit 42; \
         printf 'HEAD:%s\\n' \"$(git rev-parse HEAD 2>/dev/null || true)\"; \
         printf 'STATUS_START\\n'; \
         git -c core.quotePath=false status --porcelain=v2 -uall; \
         printf 'STATUS_END\\n'; \
         _n=0; \
         git -c core.quotePath=false diff --name-only | while IFS= read -r _p; do \
           [ -z \"$_p\" ] && continue; \
           _n=$((_n + 1)); [ $_n -gt 128 ] && break; \
           if [ -f \"$_p\" ]; then \
             _h=$(git hash-object -- \"$_p\" 2>/dev/null || true); \
             printf 'HASH\\t%s\\t%s\\n' \"$_h\" \"$_p\"; \
           fi; \
         done",
    );

    let out = run_ssh_capture(ssh, &script).ok()?;
    if !out.status.success() {
        return None;
    }
    Some(decode_lossy(&out.stdout))
}

fn capture_remote_worktree_snapshot(ssh: &SshTargetConfig) -> Option<WorktreeSnapshot> {
    let raw = capture_remote_worktree_snapshot_raw(ssh)?;
    Some(parse_remote_snapshot_output(&raw))
}

fn parse_remote_snapshot_output(text: &str) -> WorktreeSnapshot {
    let mut head_oid: Option<String> = None;
    let mut entries: HashMap<String, WorktreeEntry> = HashMap::new();
    let mut in_status = false;
    let empty_sig = WorktreeFileSig {
        exists: false,
        is_file: false,
        len: 0,
        mtime_nanos: None,
        content_hash: None,
    };

    for raw_line in text.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(h) = line.strip_prefix("HEAD:") {
            let trimmed = h.trim();
            if !trimmed.is_empty() {
                head_oid = Some(trimmed.to_string());
            }
            continue;
        }
        if line == "STATUS_START" {
            in_status = true;
            continue;
        }
        if line == "STATUS_END" {
            in_status = false;
            continue;
        }
        if in_status {
            if let Some(rest) = line.strip_prefix("1 ") {
                let parts: Vec<&str> = rest.splitn(8, ' ').collect();
                if parts.len() == 8 {
                    entries.insert(
                        parts[7].to_string(),
                        WorktreeEntry {
                            tracked: true,
                            xy: parts[0].to_string(),
                            sub: parts[1].to_string(),
                            head_hash: parts[5].to_string(),
                            index_hash: parts[6].to_string(),
                            orig_path: None,
                            file_sig: empty_sig.clone(),
                        },
                    );
                }
            } else if let Some(rest) = line.strip_prefix("2 ") {
                let parts: Vec<&str> = rest.splitn(9, ' ').collect();
                if parts.len() == 9 {
                    let (path, orig) = match parts[8].split_once('\t') {
                        Some((p, o)) => (p.to_string(), Some(o.to_string())),
                        None => (parts[8].to_string(), None),
                    };
                    entries.insert(
                        path,
                        WorktreeEntry {
                            tracked: true,
                            xy: parts[0].to_string(),
                            sub: parts[1].to_string(),
                            head_hash: parts[5].to_string(),
                            index_hash: parts[6].to_string(),
                            orig_path: orig,
                            file_sig: empty_sig.clone(),
                        },
                    );
                }
            } else if let Some(rest) = line.strip_prefix("u ") {
                let parts: Vec<&str> = rest.splitn(10, ' ').collect();
                if parts.len() == 10 {
                    entries.insert(
                        parts[9].to_string(),
                        WorktreeEntry {
                            tracked: true,
                            xy: parts[0].to_string(),
                            sub: parts[1].to_string(),
                            head_hash: parts[6].to_string(),
                            index_hash: parts[7].to_string(),
                            orig_path: None,
                            file_sig: empty_sig.clone(),
                        },
                    );
                }
            } else if let Some(path) = line.strip_prefix("? ") {
                entries.insert(
                    path.to_string(),
                    WorktreeEntry {
                        tracked: false,
                        xy: "??".to_string(),
                        sub: String::new(),
                        head_hash: String::new(),
                        index_hash: String::new(),
                        orig_path: None,
                        file_sig: empty_sig.clone(),
                    },
                );
            }
        } else if let Some(rest) = line.strip_prefix("HASH\t") {
            if let Some((oid, path)) = rest.split_once('\t') {
                if let Some(entry) = entries.get_mut(path) {
                    // Mix git blob SHA into FNV-1a u64 for exact worktree edit detection
                    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
                    for &b in oid.as_bytes() {
                        h ^= u64::from(b);
                        h = h.wrapping_mul(0x0100_0000_01b3);
                    }
                    entry.file_sig.exists = true;
                    entry.file_sig.is_file = true;
                    entry.file_sig.content_hash = Some(h);
                }
            }
        }
    }

    WorktreeSnapshot { head_oid, entries }
}

fn diff_remote_worktree_snapshots(
    ssh: &SshTargetConfig,
    before: &WorktreeSnapshot,
    after: &WorktreeSnapshot,
) -> Vec<String> {
    let mut changed = diff_snapshot_entries(&before.entries, &after.entries);
    if before.head_oid != after.head_oid {
        if let (Some(b), Some(a)) = (&before.head_oid, &after.head_oid) {
            let cd_snip = sh_cd_snippet(&ssh.remote_cwd);
            let mut script = String::new();
            if !cd_snip.is_empty() {
                script.push_str(&cd_snip);
                script.push_str("; ");
            }
            script.push_str(&format!(
                "git -c core.quotePath=false diff --name-only {} {}",
                sh_escape(b),
                sh_escape(a)
            ));
            if let Ok(out) = run_ssh_capture(ssh, &script) {
                if out.status.success() {
                    for line in decode_lossy(&out.stdout).lines() {
                        let p = line.trim();
                        if !p.is_empty() {
                            changed.insert(p.to_string());
                        }
                    }
                }
            }
        }
    }
    changed.into_iter().collect()
}

fn probe_remote_acp_models(
    ssh: &SshTargetConfig,
    provider: &AgentProvider,
    custom_command: &str,
    acp_args: &[&str],
    timeout_secs: u64,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> Result<AcpProbeResult, String> {
    let mut parts = vec![remote_path_bootstrap().to_string()];
    let cd_snip = sh_cd_snippet(&ssh.remote_cwd);
    if !cd_snip.is_empty() {
        parts.push(cd_snip);
    }

    if *provider == AgentProvider::Custom {
        let mut tokens = split_shell_args(custom_command.trim());
        if tokens.is_empty() {
            return Err("empty custom command".into());
        }
        tokens.extend(acp_args.iter().map(|s| (*s).to_string()));
        let escaped: Vec<String> = tokens.iter().map(|t| sh_escape(t)).collect();
        parts.push(format!("exec {}", escaped.join(" ")));
    } else {
        let resolver = build_remote_cli_resolver(provider, custom_command, runtimes_cfg)?;
        parts.push(resolver);
        parts.push("[ -n \"$_CLI\" ] || exit 127".to_string());
        let escaped: Vec<String> = acp_args.iter().map(|a| sh_escape(a)).collect();
        parts.push(format!("exec \"$_CLI\" {}", escaped.join(" ")));
    }

    let ssh_exe = resolve_local_ssh_exe();
    let mut ssh_args = build_ssh_base_args(ssh);
    ssh_args.push(parts.join("; "));

    let session_cwd = if ssh.remote_cwd.trim().starts_with('/') {
        ssh.remote_cwd.trim()
    } else {
        "/tmp"
    };
    probe_acp_over_command(&ssh_exe, &ssh_args, None, session_cwd, timeout_secs)
}

fn discover_remote_provider_models(
    ssh: &SshTargetConfig,
    provider: &AgentProvider,
    custom_command: &str,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> ProviderModelsResponse {
    let host_label = ssh_target_display(ssh);
    match provider {
        AgentProvider::Cursor => {
            if let Ok(acp) =
                probe_remote_acp_models(ssh, provider, "", &["acp"], 15, runtimes_cfg)
            {
                if !acp.models.is_empty() {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models: acp.models,
                        current_model_id: acp.current_model_id,
                        source: "acp".into(),
                        acp_supported: true,
                        note: Some(format!("通过 SSH ({}) cursor-agent ACP 实时读取", host_label)),
                    };
                }
            }
            let script = format!(
                "{}; _CLI=$(command -v cursor-agent 2>/dev/null || command -v agent 2>/dev/null); [ -n \"$_CLI\" ] && \"$_CLI\" models",
                remote_path_bootstrap()
            );
            if let Ok(out) = run_ssh_capture(ssh, &script) {
                if out.status.success() {
                    if let Some((models, default_id)) =
                        parse_cursor_models_text(&decode_lossy(&out.stdout))
                    {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models,
                            current_model_id: default_id,
                            source: "cli".into(),
                            acp_supported: true,
                            note: Some(format!("通过 SSH ({}) cursor-agent models 读取", host_label)),
                        };
                    }
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: true,
                note: Some(format!(
                    "SSH ({}) 未探测到 cursor-agent 或连接失败，可先测试连接或手动输入模型 ID",
                    host_label
                )),
            }
        }

        AgentProvider::Codex => {
            let script = r#"
_def=""
if [ -f "$HOME/.codex/config.toml" ]; then
  _def=$(sed -n 's/^[[:space:]]*model[[:space:]]*=[[:space:]]*["'\'']\([^"'\'']*\)["'\''].*/\1/p' "$HOME/.codex/config.toml" | head -n 1)
fi
printf 'DEFAULT:%s\n' "$_def"
if [ -f "$HOME/.codex/models_cache.json" ]; then
  cat "$HOME/.codex/models_cache.json"
fi
"#;
            if let Ok(out) = run_ssh_capture(ssh, script) {
                if out.status.success() {
                    let text = decode_lossy(&out.stdout);
                    let (default_id, json_body) = match text.split_once('\n') {
                        Some((first, rest)) => (
                            first
                                .strip_prefix("DEFAULT:")
                                .map(|s| s.trim().to_string())
                                .filter(|s| !s.is_empty()),
                            rest,
                        ),
                        None => (None, ""),
                    };
                    if let Some((models, def)) =
                        parse_codex_catalog_json(json_body, default_id.as_deref())
                    {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models,
                            current_model_id: def,
                            source: "catalog_json".into(),
                            acp_supported: false,
                            note: Some(format!("读取自 SSH ({}) 远程 Codex 模型目录", host_label)),
                        };
                    }
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: preset_codex_models(),
                current_model_id: Some("gpt-5.5".into()),
                source: "preset".into(),
                acp_supported: false,
                note: Some(format!("SSH ({}) 已加载 Codex 预设模型列表", host_label)),
            }
        }

        AgentProvider::Gemini => {
            let mut acp_supported = false;
            if let Ok(acp) = probe_remote_acp_models(
                ssh,
                provider,
                "",
                &["--experimental-acp"],
                14,
                runtimes_cfg,
            ) {
                acp_supported = acp.acp_supported;
                if !acp.models.is_empty() {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models: acp.models,
                        current_model_id: acp.current_model_id,
                        source: "acp".into(),
                        acp_supported: true,
                        note: Some(format!("通过 SSH ({}) Gemini ACP 实时读取", host_label)),
                    };
                }
            }
            let (models, default_id) = preset_gemini_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some(if acp_supported {
                    format!(
                        "SSH ({}) Gemini ACP 握手成功，但未返回 models 字段，已加载预设列表",
                        host_label
                    )
                } else {
                    format!("SSH ({}) 已加载 Gemini 常用模型列表", host_label)
                }),
            }
        }

        AgentProvider::Codebuddy => {
            let mut acp_supported = false;
            if let Ok(acp) =
                probe_remote_acp_models(ssh, provider, "", &["--acp"], 14, runtimes_cfg)
            {
                acp_supported = acp.acp_supported;
                if !acp.models.is_empty() {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models: acp.models,
                        current_model_id: acp.current_model_id,
                        source: "acp".into(),
                        acp_supported: true,
                        note: Some(format!(
                            "通过 SSH ({}) CodeBuddy ACP (--acp) 实时读取",
                            host_label
                        )),
                    };
                }
            }
            if let Ok(resolver) = build_remote_cli_resolver(provider, "", runtimes_cfg) {
                let script = format!(
                    "{}; {}; [ -n \"$_CLI\" ] && \"$_CLI\" --help 2>&1",
                    remote_path_bootstrap(),
                    resolver
                );
                if let Ok(out) = run_ssh_capture(ssh, &script) {
                    let combined = format!(
                        "{}\n{}",
                        decode_lossy(&out.stdout),
                        decode_lossy(&out.stderr)
                    );
                    if let Some((models, default_id)) = parse_codebuddy_help_models(&combined) {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models,
                            current_model_id: default_id,
                            source: "cli".into(),
                            acp_supported,
                            note: Some(format!(
                                "通过 SSH ({}) codebuddy --help 实时读取",
                                host_label
                            )),
                        };
                    }
                }
            }
            let (models, default_id) = preset_codebuddy_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some(format!(
                    "SSH ({}) 已加载 CodeBuddy 常用模型列表",
                    host_label
                )),
            }
        }

        AgentProvider::Antigravity => {
            let mut acp_supported = false;
            if let Ok(acp) =
                probe_remote_acp_models(ssh, provider, "", &["acp"], 14, runtimes_cfg)
            {
                acp_supported = acp.acp_supported;
                if !acp.models.is_empty() {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models: acp.models,
                        current_model_id: acp.current_model_id,
                        source: "acp".into(),
                        acp_supported: true,
                        note: Some(format!(
                            "通过 SSH ({}) Antigravity ACP 实时读取",
                            host_label
                        )),
                    };
                }
            }
            if let Ok(resolver) = build_remote_cli_resolver(provider, "", runtimes_cfg) {
                let script = format!(
                    "{}; {}; [ -n \"$_CLI\" ] && \"$_CLI\" models",
                    remote_path_bootstrap(),
                    resolver
                );
                if let Ok(out) = run_ssh_capture(ssh, &script) {
                    if out.status.success() {
                        if let Some((models, default_id)) =
                            parse_antigravity_models_text(&decode_lossy(&out.stdout))
                        {
                            return ProviderModelsResponse {
                                provider: provider.clone(),
                                models,
                                current_model_id: default_id,
                                source: "cli".into(),
                                acp_supported: true,
                                note: Some(format!(
                                    "通过 SSH ({}) agy models 实时读取",
                                    host_label
                                )),
                            };
                        }
                    }
                }
            }
            let (models, default_id) = preset_antigravity_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported,
                note: Some(format!(
                    "SSH ({}) 已加载 Antigravity 常用模型列表",
                    host_label
                )),
            }
        }

        AgentProvider::Claude => {
            let (models, default_id) = preset_claude_models();
            ProviderModelsResponse {
                provider: provider.clone(),
                models,
                current_model_id: default_id,
                source: "preset".into(),
                acp_supported: false,
                note: Some(format!("SSH ({}) 已加载 Claude Code 常用模型列表", host_label)),
            }
        }

        AgentProvider::Opencode => {
            if let Ok(acp) =
                probe_remote_acp_models(ssh, provider, "", &["acp"], 14, runtimes_cfg)
            {
                if !acp.models.is_empty() {
                    return ProviderModelsResponse {
                        provider: provider.clone(),
                        models: acp.models,
                        current_model_id: acp.current_model_id,
                        source: "acp".into(),
                        acp_supported: true,
                        note: Some(format!("通过 SSH ({}) OpenCode ACP 实时读取", host_label)),
                    };
                }
            }
            let script = format!(
                "{}; command -v opencode >/dev/null 2>&1 && opencode models",
                remote_path_bootstrap()
            );
            if let Ok(out) = run_ssh_capture(ssh, &script) {
                if out.status.success() {
                    if let Some(models) = parse_opencode_models_text(&decode_lossy(&out.stdout)) {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models,
                            current_model_id: None,
                            source: "cli".into(),
                            acp_supported: true,
                            note: Some(format!("通过 SSH ({}) opencode models 读取", host_label)),
                        };
                    }
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: true,
                note: Some(format!("SSH ({}) 未探测到 opencode CLI", host_label)),
            }
        }

        AgentProvider::Custom => {
            if !custom_command.is_empty() {
                if let Ok(acp) = probe_remote_acp_models(
                    ssh,
                    provider,
                    custom_command,
                    &["acp"],
                    12,
                    runtimes_cfg,
                ) {
                    if !acp.models.is_empty() {
                        return ProviderModelsResponse {
                            provider: provider.clone(),
                            models: acp.models,
                            current_model_id: acp.current_model_id,
                            source: "acp".into(),
                            acp_supported: true,
                            note: Some(format!("通过 SSH ({}) 自定义 CLI ACP 实时读取", host_label)),
                        };
                    }
                }
            }
            ProviderModelsResponse {
                provider: provider.clone(),
                models: Vec::new(),
                current_model_id: None,
                source: "none".into(),
                acp_supported: false,
                note: Some(format!(
                    "SSH ({}) 自定义 CLI 支持手动输入模型 ID，或支持 acp 子命令时点击刷新",
                    host_label
                )),
            }
        }
    }
}

pub fn list_ssh_config_hosts() -> Vec<SshConfigHost> {
    let Ok(home) = std::env::var("USERPROFILE").or_else(|_| std::env::var("HOME")) else {
        return Vec::new();
    };
    let path = PathBuf::from(home).join(".ssh").join("config");
    let Ok(raw) = fs::read_to_string(path) else {
        return Vec::new();
    };
    parse_ssh_config_text(&raw)
}

fn parse_ssh_config_text(raw: &str) -> Vec<SshConfigHost> {
    let mut hosts: Vec<SshConfigHost> = Vec::new();
    let mut current_indices: Vec<usize> = Vec::new();

    for line in raw.lines() {
        let stripped = line.split('#').next().unwrap_or("").trim();
        if stripped.is_empty() {
            continue;
        }
        let mut parts = stripped.splitn(2, |c: char| c.is_whitespace() || c == '=');
        let key = parts.next().unwrap_or("").trim().to_ascii_lowercase();
        let val = parts
            .next()
            .unwrap_or("")
            .trim()
            .trim_start_matches('=')
            .trim();
        if val.is_empty() {
            continue;
        }

        if key == "host" {
            current_indices.clear();
            for pattern in val.split_whitespace() {
                if pattern.contains('*') || pattern.contains('?') || pattern.starts_with('!') {
                    continue;
                }
                if let Some(pos) = hosts.iter().position(|h| h.alias == pattern) {
                    current_indices.push(pos);
                } else {
                    let idx = hosts.len();
                    hosts.push(SshConfigHost {
                        alias: pattern.to_string(),
                        host_name: None,
                        user: None,
                        port: None,
                        identity_file: None,
                    });
                    current_indices.push(idx);
                }
            }
            continue;
        }

        if key == "match" {
            current_indices.clear();
            continue;
        }

        let clean_val = val.trim_matches('"').to_string();
        for &idx in &current_indices {
            if let Some(entry) = hosts.get_mut(idx) {
                match key.as_str() {
                    "hostname" if entry.host_name.is_none() => {
                        entry.host_name = Some(clean_val.clone());
                    }
                    "user" if entry.user.is_none() => {
                        entry.user = Some(clean_val.clone());
                    }
                    "port" if entry.port.is_none() => {
                        entry.port = clean_val.parse::<u16>().ok();
                    }
                    "identityfile" if entry.identity_file.is_none() => {
                        entry.identity_file = Some(clean_val.clone());
                    }
                    _ => {}
                }
            }
        }
    }

    hosts
}

pub fn test_ssh_agent(
    req: TestSshAgentRequest,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> SshTestResult {
    let start = std::time::Instant::now();
    let ssh = match normalize_ssh_config(Some(req.ssh)) {
        Some(mut cfg) => {
            cfg.enabled = true;
            cfg
        }
        None => {
            return SshTestResult {
                ok: false,
                latency_ms: 0,
                remote_info: String::new(),
                remote_cli_path: None,
                remote_cwd_exists: false,
                remote_has_git: false,
                message: "请先填写 SSH 主机名或 ~/.ssh/config 别名".into(),
            };
        }
    };
    if ssh.host.is_empty() {
        return SshTestResult {
            ok: false,
            latency_ms: 0,
            remote_info: String::new(),
            remote_cli_path: None,
            remote_cwd_exists: false,
            remote_has_git: false,
            message: "请先填写 SSH 主机名或 ~/.ssh/config 别名".into(),
        };
    }

    let cli_resolver =
        match build_remote_cli_resolver(&req.provider, &req.custom_command, runtimes_cfg) {
        Ok(r) => r,
        Err(e) => {
            return SshTestResult {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                remote_info: String::new(),
                remote_cli_path: None,
                remote_cwd_exists: false,
                remote_has_git: false,
                message: e,
            };
        }
    };

    let dir_check = if ssh.remote_cwd.is_empty() {
        "_CWD_OK=1; _GIT_OK=$(git rev-parse --is-inside-work-tree >/dev/null 2>&1 && echo 1 || echo 0)".to_string()
    } else {
        let target_expr = if ssh.remote_cwd == "~" {
            "\"$HOME\"".to_string()
        } else if let Some(rest) = ssh.remote_cwd.strip_prefix("~/") {
            format!("\"$HOME/\"{}", sh_escape(rest))
        } else {
            sh_escape(&ssh.remote_cwd)
        };
        format!(
            "if [ -d {d} ]; then _CWD_OK=1; _GIT_OK=$(git -C {d} rev-parse --is-inside-work-tree >/dev/null 2>&1 && echo 1 || echo 0); else _CWD_OK=0; _GIT_OK=0; fi",
            d = target_expr
        )
    };

    let probe_script = format!(
        "{boot}; {resolver}; {dir_check}; \
         printf 'INFO:%s\\n' \"$(uname -sn 2>/dev/null || hostname)\"; \
         printf 'CLI:%s\\n' \"$_CLI\"; \
         printf 'CWD:%s\\n' \"$_CWD_OK\"; \
         printf 'GIT:%s\\n' \"$_GIT_OK\"",
        boot = remote_path_bootstrap(),
        resolver = cli_resolver,
        dir_check = dir_check,
    );

    let out = match run_ssh_capture(&ssh, &probe_script) {
        Ok(o) => o,
        Err(err) => {
            return SshTestResult {
                ok: false,
                latency_ms: start.elapsed().as_millis() as u64,
                remote_info: String::new(),
                remote_cli_path: None,
                remote_cwd_exists: false,
                remote_has_git: false,
                message: err,
            };
        }
    };

    let latency_ms = start.elapsed().as_millis() as u64;
    if !out.status.success() {
        let stderr = decode_lossy(&out.stderr).trim().to_string();
        let detail = if stderr.is_empty() {
            format!("SSH 连接失败 (exit {:?})", out.status.code())
        } else {
            stderr
        };
        return SshTestResult {
            ok: false,
            latency_ms,
            remote_info: String::new(),
            remote_cli_path: None,
            remote_cwd_exists: false,
            remote_has_git: false,
            message: format!("SSH 连接失败（需免密登录/ssh-agent）：{}", detail),
        };
    }

    let stdout = decode_lossy(&out.stdout);
    let mut remote_info = String::new();
    let mut remote_cli_path: Option<String> = None;
    let mut remote_cwd_exists = false;
    let mut remote_has_git = false;

    for raw_line in stdout.lines() {
        let line = raw_line.trim_end_matches('\r');
        if let Some(v) = line.strip_prefix("INFO:") {
            remote_info = v.trim().to_string();
        } else if let Some(v) = line.strip_prefix("CLI:") {
            let trimmed = v.trim();
            if !trimmed.is_empty() {
                remote_cli_path = Some(trimmed.to_string());
            }
        } else if let Some(v) = line.strip_prefix("CWD:") {
            remote_cwd_exists = v.trim() == "1";
        } else if let Some(v) = line.strip_prefix("GIT:") {
            remote_has_git = v.trim() == "1";
        }
    }

    let ok = remote_cli_path.is_some() && remote_cwd_exists;
    let message = match (&remote_cli_path, remote_cwd_exists) {
        (Some(cli), true) => format!(
            "连接成功 ({}ms) · {} · CLI: {}{}",
            latency_ms,
            remote_info,
            cli,
            if remote_has_git { " · Git 仓库就绪" } else { "" }
        ),
        (None, true) => format!(
            "SSH 已连通 ({}ms，{})，但远程未找到 {:?} CLI（检查 PATH 或安装对应工具）",
            latency_ms, remote_info, req.provider
        ),
        (Some(cli), false) => format!(
            "SSH 已连通 ({}ms，CLI: {})，但远程工作目录不存在：{}",
            latency_ms, cli, ssh.remote_cwd
        ),
        (None, false) => format!(
            "SSH 已连通 ({}ms)，但远程目录不存在且未找到 {:?} CLI",
            latency_ms, req.provider
        ),
    };

    SshTestResult {
        ok,
        latency_ms,
        remote_info,
        remote_cli_path,
        remote_cwd_exists,
        remote_has_git,
        message,
    }
}

// ==================== Agent Runtime Auto-Update & Version Manager ====================

#[derive(Debug, Default, Clone)]
struct LocalRuntimeInstall {
    current_version: Option<String>,
    npm_package: Option<String>,
    npm_registry: Option<String>,
}

fn inspect_local_runtime_install(
    provider: &AgentProvider,
    resolved_path: &str,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> LocalRuntimeInstall {
    let exe_path = Path::new(resolved_path);

    // 1. Check if this is an npm global shim (`.cmd` / `.ps1`) pointing into `node_modules/<pkg>`
    if let Some((pkg_name, pkg_json_path)) = detect_npm_shim_package(exe_path) {
        let mut version: Option<String> = None;
        let mut registry: Option<String> = None;
        if let Ok(raw) = fs::read_to_string(&pkg_json_path) {
            if let Ok(val) = serde_json::from_str::<serde_json::Value>(&raw) {
                version = val
                    .get("version")
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
                registry = val
                    .get("publishConfig")
                    .and_then(|p| p.get("registry"))
                    .and_then(|v| v.as_str())
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty());
            }
        }
        if registry.is_none() {
            for (scope, reg_url) in &runtimes_cfg.npm_registry_by_scope {
                let prefix = if scope.ends_with('/') {
                    scope.clone()
                } else {
                    format!("{}/", scope)
                };
                if pkg_name.starts_with(&prefix) && !reg_url.trim().is_empty() {
                    registry = Some(reg_url.trim().to_string());
                    break;
                }
            }
        }
        return LocalRuntimeInstall {
            current_version: version,
            npm_package: Some(pkg_name),
            npm_registry: registry,
        };
    }

    // 2. Cursor Agent stores dated version directories under `<dir>/versions/<ver>`
    if *provider == AgentProvider::Cursor {
        if let Some(ver) = detect_cursor_agent_version_dir(exe_path) {
            return LocalRuntimeInstall {
                current_version: Some(ver),
                npm_package: None,
                npm_registry: None,
            };
        }
    }

    // 3. Official Codex Desktop App / IDE extension bundled `codex.exe`
    if *provider == AgentProvider::Codex && is_codex_bundled_binary(resolved_path) {
        let ver = probe_cli_version_stdout(resolved_path)
            .map(|v| format!("{} (Codex App)", v))
            .unwrap_or_else(|| "Codex App 内置引擎".into());
        return LocalRuntimeInstall {
            current_version: Some(ver),
            npm_package: None,
            npm_registry: None,
        };
    }

    LocalRuntimeInstall::default()
}

fn detect_npm_shim_package(exe_path: &Path) -> Option<(String, PathBuf)> {
    let parent = exe_path.parent()?;
    // Prefer reading sibling `.cmd` if `exe_path` is `.ps1` or vice versa
    let candidates = [
        exe_path.to_path_buf(),
        exe_path.with_extension("cmd"),
        exe_path.with_extension("ps1"),
    ];
    for candidate in candidates {
        let Ok(content) = fs::read_to_string(&candidate) else {
            continue;
        };
        if let Some(pkg) = extract_npm_package_from_shim(&content) {
            let mut pkg_json = parent.join("node_modules");
            for seg in pkg.split('/') {
                pkg_json = pkg_json.join(seg);
            }
            pkg_json = pkg_json.join("package.json");
            if pkg_json.is_file() {
                return Some((pkg, pkg_json));
            }
        }
    }
    None
}

fn extract_npm_package_from_shim(shim_text: &str) -> Option<String> {
    let normalized = shim_text.replace('\\', "/");
    let marker = "node_modules/";
    let idx = normalized.find(marker)?;
    let rest = &normalized[idx + marker.len()..];
    let mut parts = rest.split('/').filter(|s| !s.is_empty());
    let first = parts.next()?.trim_matches(['"', '\'', ' ']);
    if first.starts_with('@') {
        let second = parts.next()?.trim_matches(['"', '\'', ' ']);
        if !second.is_empty() {
            return Some(format!("{}/{}", first, second));
        }
        None
    } else if !first.is_empty() {
        Some(first.to_string())
    } else {
        None
    }
}

fn detect_cursor_agent_version_dir(exe_path: &Path) -> Option<String> {
    let parent = exe_path.parent()?;
    let versions_dir = parent.join("versions");
    let mut dirs: Vec<String> = fs::read_dir(&versions_dir)
        .ok()?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    dirs.sort();
    dirs.pop()
}

fn probe_cli_version_stdout(exe_path: &str) -> Option<String> {
    let (program, args) = wrap_windows_executable(exe_path, vec!["--version".to_string()]);
    let out = silent_command(&program).args(&args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let text = decode_lossy(&out.stdout);
    let first = text.lines().map(|l| l.trim()).find(|l| !l.is_empty())?;
    Some(first.trim_start_matches('v').to_string())
}

fn is_version_newer(current: Option<&str>, latest: &str) -> bool {
    let Some(cur) = current.map(|s| s.trim().trim_start_matches('v')).filter(|s| !s.is_empty()) else {
        return true;
    };
    let lat = latest.trim().trim_start_matches('v');
    if cur == lat {
        return false;
    }
    let parse_tuple = |v: &str| -> Option<Vec<u64>> {
        let core = v.split(['-', '+']).next()?;
        let nums: Option<Vec<u64>> = core.split('.').map(|p| p.parse::<u64>().ok()).collect();
        nums.filter(|v| !v.is_empty())
    };
    if let (Some(c), Some(l)) = (parse_tuple(cur), parse_tuple(lat)) {
        let max_len = c.len().max(l.len());
        for i in 0..max_len {
            let cv = *c.get(i).unwrap_or(&0);
            let lv = *l.get(i).unwrap_or(&0);
            if lv != cv {
                return lv > cv;
            }
        }
        return cur != lat;
    }
    cur != lat
}

fn query_npm_latest_version(pkg: &str, registry: Option<&str>) -> Result<String, String> {
    let npm_exe = resolve_cli_on_machine("npm").unwrap_or_else(|| "npm".to_string());
    let mut args = vec!["view".to_string(), pkg.to_string(), "version".to_string()];
    if let Some(reg) = registry {
        args.push(format!("--registry={}", reg));
    }
    let (program, full_args) = wrap_windows_executable(&npm_exe, args);
    let out = silent_command(&program)
        .args(&full_args)
        .output()
        .map_err(|e| format!("无法执行 npm view: {}", e))?;
    if !out.status.success() {
        let stderr = decode_lossy(&out.stderr).trim().to_string();
        return Err(summarize_short_error(&stderr, "查询最新版本失败"));
    }
    let ver = decode_lossy(&out.stdout)
        .lines()
        .map(|l| l.trim())
        .find(|l| !l.is_empty())
        .unwrap_or("")
        .to_string();
    if ver.is_empty() {
        Err("npm 返回版本号为空".into())
    } else {
        Ok(ver)
    }
}

fn install_npm_global_latest(pkg: &str, registry: Option<&str>) -> Result<(), String> {
    let npm_exe = resolve_cli_on_machine("npm").unwrap_or_else(|| "npm".to_string());
    let mut args = vec![
        "install".to_string(),
        "-g".to_string(),
        format!("{}@latest", pkg),
        "--no-audit".to_string(),
        "--no-fund".to_string(),
    ];
    if let Some(reg) = registry {
        args.push(format!("--registry={}", reg));
    }
    let (program, full_args) = wrap_windows_executable(&npm_exe, args);
    let out = silent_command(&program)
        .args(&full_args)
        .output()
        .map_err(|e| format!("无法执行 npm install: {}", e))?;
    if !out.status.success() {
        let stderr = decode_lossy(&out.stderr).trim().to_string();
        return Err(summarize_short_error(&stderr, "npm 更新失败"));
    }
    Ok(())
}

fn run_native_cli_update(provider: &AgentProvider, exe_path: &str) -> Result<String, String> {
    let subcmd = match provider {
        AgentProvider::Cursor
        | AgentProvider::Antigravity
        | AgentProvider::Claude
        | AgentProvider::Codebuddy => "update",
        AgentProvider::Opencode => "upgrade",
        _ => return Err("该 CLI 暂不支持原生自更新".into()),
    };

    // For Cursor Agent on Windows, invoke the `.ps1` / `.cmd` launcher directly (not raw node.exe)
    // so `promote-staged.cmd` executes cleanly after download.
    let (program, full_args) = if *provider == AgentProvider::Cursor {
        #[cfg(target_os = "windows")]
        {
            let p = Path::new(exe_path);
            let ps1 = if exe_path.to_ascii_lowercase().ends_with(".ps1") {
                p.to_path_buf()
            } else {
                p.with_extension("ps1")
            };
            if ps1.is_file() {
                (
                    "powershell.exe".to_string(),
                    vec![
                        "-NoProfile".to_string(),
                        "-ExecutionPolicy".to_string(),
                        "Bypass".to_string(),
                        "-File".to_string(),
                        ps1.to_string_lossy().to_string(),
                        subcmd.to_string(),
                    ],
                )
            } else {
                wrap_windows_executable(exe_path, vec![subcmd.to_string()])
            }
        }
        #[cfg(not(target_os = "windows"))]
        {
            (exe_path.to_string(), vec![subcmd.to_string()])
        }
    } else {
        wrap_windows_executable(exe_path, vec![subcmd.to_string()])
    };

    let out = silent_command(&program)
        .args(&full_args)
        .output()
        .map_err(|e| format!("无法执行 {} {}: {}", provider_display_name(provider), subcmd, e))?;

    let combined = format!(
        "{}\n{}",
        decode_lossy(&out.stdout).trim(),
        decode_lossy(&out.stderr).trim()
    );
    if !out.status.success() {
        return Err(summarize_short_error(&combined, "原生更新命令执行失败"));
    }
    Ok(combined.trim().to_string())
}

fn summarize_short_error(raw: &str, fallback: &str) -> String {
    let picked = raw
        .lines()
        .map(|l| l.trim())
        .find(|l| {
            !l.is_empty()
                && (l.to_ascii_lowercase().contains("error")
                    || l.to_ascii_lowercase().contains("err!")
                    || l.to_ascii_lowercase().contains("failed"))
        })
        .or_else(|| raw.lines().map(|l| l.trim()).find(|l| !l.is_empty()))
        .unwrap_or(fallback);
    if picked.chars().count() > 160 {
        format!("{}…", picked.chars().take(160).collect::<String>())
    } else {
        picked.to_string()
    }
}

fn provider_display_name(provider: &AgentProvider) -> &'static str {
    match provider {
        AgentProvider::Cursor => "cursor-agent",
        AgentProvider::Codex => "codex",
        AgentProvider::Antigravity => "agy",
        AgentProvider::Gemini => "gemini",
        AgentProvider::Codebuddy => "codebuddy",
        AgentProvider::Claude => "claude",
        AgentProvider::Opencode => "opencode",
        AgentProvider::Custom => "custom",
    }
}

fn check_or_update_single_runtime(
    manager: &AdeManager,
    app: &AppHandle,
    rt: &RuntimeInfo,
    auto_update: bool,
    force_update: bool,
) {
    let Some(exe_path) = rt.resolved_path.as_deref() else {
        return;
    };

    let rt_cfg = manager.project_config().runtimes;
    let install = inspect_local_runtime_install(&rt.provider, exe_path, &rt_cfg);
    let current_ver = install
        .current_version
        .clone()
        .or_else(|| probe_cli_version_stdout(exe_path));

    manager.set_runtime_update_status(
        app,
        RuntimeUpdateInfo {
            provider: rt.provider.clone(),
            current_version: current_ver.clone(),
            latest_version: None,
            state: RuntimeUpdateState::Checking,
            message: Some("正在检查更新...".into()),
            package_name: install.npm_package.clone(),
            checked_at_ms: Some(now_ms()),
        },
    );

    // Branch A: NPM-managed CLI (@openai/codex / @google/gemini-cli / etc.)
    if let Some(pkg) = install.npm_package.as_deref() {
        let latest = match query_npm_latest_version(pkg, install.npm_registry.as_deref()) {
            Ok(v) => v,
            Err(err) => {
                manager.set_runtime_update_status(
                    app,
                    RuntimeUpdateInfo {
                        provider: rt.provider.clone(),
                        current_version: current_ver,
                        latest_version: None,
                        state: RuntimeUpdateState::Failed,
                        message: Some(err),
                        package_name: Some(pkg.to_string()),
                        checked_at_ms: Some(now_ms()),
                    },
                );
                return;
            }
        };

        let has_update = is_version_newer(current_ver.as_deref(), &latest);
        if !has_update && !force_update {
            manager.set_runtime_update_status(
                app,
                RuntimeUpdateInfo {
                    provider: rt.provider.clone(),
                    current_version: current_ver.or_else(|| Some(latest.clone())),
                    latest_version: Some(latest),
                    state: RuntimeUpdateState::UpToDate,
                    message: Some("已是最新版本".into()),
                    package_name: Some(pkg.to_string()),
                    checked_at_ms: Some(now_ms()),
                },
            );
            return;
        }

        if has_update && !auto_update && !force_update {
            manager.set_runtime_update_status(
                app,
                RuntimeUpdateInfo {
                    provider: rt.provider.clone(),
                    current_version: current_ver.clone(),
                    latest_version: Some(latest.clone()),
                    state: RuntimeUpdateState::UpdateAvailable,
                    message: Some(format!(
                        "发现新版本 {} → {}",
                        current_ver.as_deref().unwrap_or("?"),
                        latest
                    )),
                    package_name: Some(pkg.to_string()),
                    checked_at_ms: Some(now_ms()),
                },
            );
            return;
        }

        if manager.has_active_run_for_provider(&rt.provider) {
            manager.set_runtime_update_status(
                app,
                RuntimeUpdateInfo {
                    provider: rt.provider.clone(),
                    current_version: current_ver,
                    latest_version: Some(latest),
                    state: if has_update {
                        RuntimeUpdateState::UpdateAvailable
                    } else {
                        RuntimeUpdateState::UpToDate
                    },
                    message: Some("当前有该 Agent 的运行中任务，已跳过自动更新".into()),
                    package_name: Some(pkg.to_string()),
                    checked_at_ms: Some(now_ms()),
                },
            );
            return;
        }

        manager.set_runtime_update_status(
            app,
            RuntimeUpdateInfo {
                provider: rt.provider.clone(),
                current_version: current_ver.clone(),
                latest_version: Some(latest.clone()),
                state: RuntimeUpdateState::Updating,
                message: Some(format!("正在更新至 {}...", latest)),
                package_name: Some(pkg.to_string()),
                checked_at_ms: Some(now_ms()),
            },
        );

        match install_npm_global_latest(pkg, install.npm_registry.as_deref()) {
            Ok(()) => {
                let after = inspect_local_runtime_install(&rt.provider, exe_path, &rt_cfg)
                    .current_version
                    .or_else(|| Some(latest.clone()));
                manager.clear_model_cache_for_provider(&rt.provider);
                let changed = current_ver.as_deref() != after.as_deref();
                manager.set_runtime_update_status(
                    app,
                    RuntimeUpdateInfo {
                        provider: rt.provider.clone(),
                        current_version: after.clone(),
                        latest_version: Some(latest),
                        state: if changed {
                            RuntimeUpdateState::Updated
                        } else {
                            RuntimeUpdateState::UpToDate
                        },
                        message: Some(if changed {
                            format!(
                                "已更新: {} → {}",
                                current_ver.as_deref().unwrap_or("?"),
                                after.as_deref().unwrap_or("latest")
                            )
                        } else {
                            "已是最新版本".into()
                        }),
                        package_name: Some(pkg.to_string()),
                        checked_at_ms: Some(now_ms()),
                    },
                );
                manager.emit_snapshot(app);
            }
            Err(err) => {
                manager.set_runtime_update_status(
                    app,
                    RuntimeUpdateInfo {
                        provider: rt.provider.clone(),
                        current_version: current_ver,
                        latest_version: Some(latest),
                        state: RuntimeUpdateState::Failed,
                        message: Some(err),
                        package_name: Some(pkg.to_string()),
                        checked_at_ms: Some(now_ms()),
                    },
                );
            }
        }
        return;
    }

    // Branch B: Native self-updating CLI (cursor-agent / claude / opencode) or App-managed Codex
    if rt.provider == AgentProvider::Codex {
        manager.set_runtime_update_status(
            app,
            RuntimeUpdateInfo {
                provider: rt.provider.clone(),
                current_version: current_ver.clone(),
                latest_version: current_ver,
                state: RuntimeUpdateState::UpToDate,
                message: Some(if is_codex_bundled_binary(exe_path) {
                    "由 Codex Desktop App / 扩展自动管理更新".into()
                } else {
                    "本地官方 Codex 已就绪".into()
                }),
                package_name: None,
                checked_at_ms: Some(now_ms()),
            },
        );
        return;
    }

    if !auto_update && !force_update {
        manager.set_runtime_update_status(
            app,
            RuntimeUpdateInfo {
                provider: rt.provider.clone(),
                current_version: current_ver,
                latest_version: None,
                state: RuntimeUpdateState::UpToDate,
                message: Some("支持原生自更新，点击右侧更新按钮执行".into()),
                package_name: None,
                checked_at_ms: Some(now_ms()),
            },
        );
        return;
    }

    if manager.has_active_run_for_provider(&rt.provider) {
        manager.set_runtime_update_status(
            app,
            RuntimeUpdateInfo {
                provider: rt.provider.clone(),
                current_version: current_ver,
                latest_version: None,
                state: RuntimeUpdateState::Idle,
                message: Some("当前有该 Agent 的运行中任务，已跳过自动更新".into()),
                package_name: None,
                checked_at_ms: Some(now_ms()),
            },
        );
        return;
    }

    manager.set_runtime_update_status(
        app,
        RuntimeUpdateInfo {
            provider: rt.provider.clone(),
            current_version: current_ver.clone(),
            latest_version: None,
            state: RuntimeUpdateState::Updating,
            message: Some("正在检查并自更新...".into()),
            package_name: None,
            checked_at_ms: Some(now_ms()),
        },
    );

    match run_native_cli_update(&rt.provider, exe_path) {
        Ok(_out) => {
            let after = inspect_local_runtime_install(&rt.provider, exe_path, &rt_cfg)
                .current_version
                .or_else(|| probe_cli_version_stdout(exe_path))
                .or_else(|| current_ver.clone());
            let changed = current_ver.as_deref() != after.as_deref();
            if changed {
                manager.clear_model_cache_for_provider(&rt.provider);
            }
            manager.set_runtime_update_status(
                app,
                RuntimeUpdateInfo {
                    provider: rt.provider.clone(),
                    current_version: after.clone(),
                    latest_version: after.clone(),
                    state: if changed {
                        RuntimeUpdateState::Updated
                    } else {
                        RuntimeUpdateState::UpToDate
                    },
                    message: Some(if changed {
                        format!(
                            "已更新: {} → {}",
                            current_ver.as_deref().unwrap_or("?"),
                            after.as_deref().unwrap_or("latest")
                        )
                    } else {
                        "已是最新版本".into()
                    }),
                    package_name: None,
                    checked_at_ms: Some(now_ms()),
                },
            );
            if changed {
                manager.emit_snapshot(app);
            }
        }
        Err(err) => {
            manager.set_runtime_update_status(
                app,
                RuntimeUpdateInfo {
                    provider: rt.provider.clone(),
                    current_version: current_ver,
                    latest_version: None,
                    state: RuntimeUpdateState::Failed,
                    message: Some(err),
                    package_name: None,
                    checked_at_ms: Some(now_ms()),
                },
            );
        }
    }
}

fn run_remote_runtime_update(
    req: &UpdateRemoteRuntimeRequest,
    runtimes_cfg: &RuntimeOverridesConfig,
) -> RemoteUpdateResult {
    let Some(mut ssh) = normalize_ssh_config(Some(req.ssh.clone())) else {
        return RemoteUpdateResult {
            ok: false,
            before_version: None,
            after_version: None,
            message: "SSH 配置不完整".into(),
        };
    };
    ssh.enabled = true;
    if ssh.host.is_empty() {
        return RemoteUpdateResult {
            ok: false,
            before_version: None,
            after_version: None,
            message: "未配置 SSH 主机".into(),
        };
    }

    let resolver =
        match build_remote_cli_resolver(&req.provider, &req.custom_command, runtimes_cfg) {
            Ok(r) => r,
            Err(e) => {
                return RemoteUpdateResult {
                    ok: false,
                    before_version: None,
                    after_version: None,
                    message: e,
                };
            }
        };

    let custom_override = runtimes_cfg
        .remote_update_commands
        .get(req.provider.key())
        .map(|s| s.trim())
        .filter(|s| !s.is_empty());

    let update_body: &str = if let Some(cmd) = custom_override {
        cmd
    } else {
        match req.provider {
            AgentProvider::Cursor => r#""$_CLI" update"#,
            AgentProvider::Codex => {
                r#"npm install -g @openai/codex@latest --no-audit --no-fund"#
            }
            AgentProvider::Antigravity => r#""$_CLI" update"#,
            AgentProvider::Gemini => {
                r#"npm install -g @google/gemini-cli@latest --no-audit --no-fund"#
            }
            AgentProvider::Codebuddy => r#""$_CLI" update"#,
            AgentProvider::Claude => {
                r#"if "$_CLI" update; then true; else npm install -g @anthropic-ai/claude-code@latest --no-audit --no-fund; fi"#
            }
            AgentProvider::Opencode => {
                r#"if "$_CLI" upgrade; then true; else npm install -g opencode-ai@latest --no-audit --no-fund; fi"#
            }
            AgentProvider::Custom => {
                return RemoteUpdateResult {
                    ok: false,
                    before_version: None,
                    after_version: None,
                    message: "自定义 CLI 无法推断更新方式，请在远程主机手动更新".into(),
                };
            }
        }
    };

    let script = format!(
        "{boot}; {resolver}; \
         [ -n \"$_CLI\" ] || {{ echo 'Remote CLI not found' >&2; exit 127; }}; \
         _BEFORE=$(\"$_CLI\" --version 2>/dev/null | head -n 1 || true); \
         printf 'BEFORE:%s\\n' \"$_BEFORE\"; \
         {update_body}; _RC=$?; \
         _AFTER=$(\"$_CLI\" --version 2>/dev/null | head -n 1 || true); \
         printf 'AFTER:%s\\n' \"$_AFTER\"; \
         exit $_RC",
        boot = remote_path_bootstrap(),
        resolver = resolver,
        update_body = update_body,
    );

    let out = match run_ssh_capture(&ssh, &script) {
        Ok(o) => o,
        Err(e) => {
            return RemoteUpdateResult {
                ok: false,
                before_version: None,
                after_version: None,
                message: e,
            };
        }
    };

    let stdout = decode_lossy(&out.stdout);
    let stderr = decode_lossy(&out.stderr);
    let mut before_version = None;
    let mut after_version = None;
    for line in stdout.lines() {
        let l = line.trim_end_matches('\r');
        if let Some(v) = l.strip_prefix("BEFORE:") {
            let t = v.trim();
            if !t.is_empty() {
                before_version = Some(t.to_string());
            }
        } else if let Some(v) = l.strip_prefix("AFTER:") {
            let t = v.trim();
            if !t.is_empty() {
                after_version = Some(t.to_string());
            }
        }
    }

    if !out.status.success() {
        return RemoteUpdateResult {
            ok: false,
            before_version,
            after_version,
            message: summarize_short_error(&stderr, "远程更新失败"),
        };
    }

    let msg = match (&before_version, &after_version) {
        (Some(b), Some(a)) if b != a => format!("远程已更新: {} → {}", b, a),
        (_, Some(a)) => format!("远程已是最新 ({})", a),
        _ => "远程更新命令执行完成".into(),
    };
    RemoteUpdateResult {
        ok: true,
        before_version,
        after_version,
        message: msg,
    }
}

#[cfg(test)]
mod tests {
    use super::{
        agent_host_key, build_agent_prompt, build_detached_remote_launch_script,
        build_detached_remote_watch_script, build_readonly_supervisor_profile, build_resume_prompt,
        build_ssh_provider_command, build_standard_provider_args,
        consume_detached_watch_stream, diff_snapshot_entries, extract_npm_package_from_shim,
        is_version_newer, parse_acp_session_models, parse_codebuddy_help_models,
        parse_porcelain_v2_z, parse_remote_snapshot_output, parse_ssh_config_text,
        parse_supervisor_verdict, resolve_comment_dispatch, sh_cd_snippet, sh_escape,
        split_shell_args, truncate_chars, AgentProfile, AgentProvider, AgentRun, CodexCloudConfig,
        DetachedWatchOutcome, Issue, IssueComment, IssuePriority, IssueStatus, SshTargetConfig,
        StreamLineDecoder, StreamProtocol, SupervisorDecision, WorktreeEntry, WorktreeFileSig,
    };
    use crate::project_config::RuntimeOverridesConfig;
    use std::collections::HashMap;

    fn sample_entry(xy: &str, hash: Option<u64>) -> WorktreeEntry {
        WorktreeEntry {
            tracked: xy != "??",
            xy: xy.to_string(),
            sub: "N...".to_string(),
            head_hash: "aaaa".to_string(),
            index_hash: "aaaa".to_string(),
            orig_path: None,
            file_sig: WorktreeFileSig {
                exists: true,
                is_file: true,
                len: 42,
                mtime_nanos: Some(1_000),
                content_hash: hash,
            },
        }
    }

    #[test]
    fn parses_porcelain_v2_z_including_renames_and_untracked() {
        let raw = concat!(
            "1 .M N... 100644 100644 100644 aaaa bbbb Source/My File.cpp\0",
            "2 R. N... 100644 100644 100644 aaaa bbbb R100 new/name.ts\0old/name.ts\0",
            "? untracked/中文文件.ts\0",
        );
        let parsed = parse_porcelain_v2_z(raw.as_bytes());
        assert_eq!(parsed.len(), 3);
        assert_eq!(parsed[0].0, "Source/My File.cpp");
        assert_eq!(parsed[1].0, "new/name.ts");
        assert_eq!(parsed[1].1.orig_path.as_deref(), Some("old/name.ts"));
        assert_eq!(parsed[2].0, "untracked/中文文件.ts");
        assert!(!parsed[2].1.tracked);
    }

    #[test]
    fn diff_snapshot_excludes_untouched_preexisting_dirty_files() {
        let mut before = HashMap::new();
        before.insert("AGENTS.md".to_string(), sample_entry(".D", None));
        before.insert("Source/App.cpp".to_string(), sample_entry(".M", Some(111)));

        let after = before.clone();
        let changed = diff_snapshot_entries(&before, &after);
        assert!(changed.is_empty());
    }

    #[test]
    fn diff_snapshot_detects_reedited_dirty_file_new_file_and_revert() {
        let mut before = HashMap::new();
        before.insert("untouched.cpp".to_string(), sample_entry(".M", Some(100)));
        before.insert("already_dirty.ts".to_string(), sample_entry(".M", Some(200)));
        before.insert("reverted.ts".to_string(), sample_entry(".M", Some(300)));

        let mut after = HashMap::new();
        after.insert("untouched.cpp".to_string(), sample_entry(".M", Some(100)));
        // Same byte length & mtime, but content hash changed
        after.insert("already_dirty.ts".to_string(), sample_entry(".M", Some(201)));
        after.insert("brand_new.ts".to_string(), sample_entry("??", Some(400)));

        let changed: Vec<String> = diff_snapshot_entries(&before, &after).into_iter().collect();
        assert_eq!(changed, vec!["already_dirty.ts", "brand_new.ts", "reverted.ts"]);
    }

    #[test]
    fn parses_acp_available_models_shape() {
        let val = serde_json::json!({
            "sessionId": "s1",
            "models": {
                "currentModelId": "grok-4.7[context=256k,reasoning_effort=high,fast=true]",
                "availableModels": [
                    {"modelId": "auto-smart[optimize_for=balanced]", "name": "Auto Balance"},
                    {"modelId": "grok-4.7[context=256k,reasoning_effort=high,fast=true]", "name": "grok-4.7"}
                ]
            }
        });
        let (models, current) = parse_acp_session_models(&val);
        assert_eq!(models.len(), 2);
        assert_eq!(
            current.as_deref(),
            Some("grok-4.7[context=256k,reasoning_effort=high,fast=true]")
        );
        assert!(models[1].is_default);
    }

    #[test]
    fn parses_acp_config_options_model_shape() {
        let val = serde_json::json!({
            "sessionId": "s2",
            "configOptions": [
                {
                    "id": "model",
                    "category": "model",
                    "currentValue": "claude-opus-4-6",
                    "options": [
                        {"value": "claude-sonnet-4-6", "name": "Claude Sonnet 4.6"},
                        {"value": "claude-opus-4-6", "name": "Claude Opus 4.6"}
                    ]
                }
            ]
        });
        let (models, current) = parse_acp_session_models(&val);
        assert_eq!(models.len(), 2);
        assert_eq!(current.as_deref(), Some("claude-opus-4-6"));
        assert!(models[1].is_default);
    }

    #[test]
    fn ssh_escaping_and_cd_snippet_handle_tilde_and_quotes() {
        assert_eq!(sh_escape("a'b c"), "'a'\\''b c'");
        assert_eq!(sh_cd_snippet(""), "");
        assert!(sh_cd_snippet("~/work/project").starts_with("cd \"$HOME/\"'work/project'"));
        assert!(sh_cd_snippet("/data/my repo").starts_with("cd '/data/my repo'"));
    }

    #[test]
    fn parses_ssh_config_hosts_skipping_wildcards() {
        let cfg = r#"
# comment
Host *
  ServerAliveInterval 60

Host dev-linux gpu-box
  HostName 10.0.0.8
  User developer
  Port 2222
  IdentityFile ~/.ssh/id_ed25519
"#;
        let hosts = parse_ssh_config_text(cfg);
        assert_eq!(hosts.len(), 2);
        assert_eq!(hosts[0].alias, "dev-linux");
        assert_eq!(hosts[0].host_name.as_deref(), Some("10.0.0.8"));
        assert_eq!(hosts[0].user.as_deref(), Some("developer"));
        assert_eq!(hosts[0].port, Some(2222));
        assert_eq!(hosts[1].alias, "gpu-box");
    }

    #[test]
    fn builds_ssh_provider_command_with_non_interactive_flags() {
        let ssh = SshTargetConfig {
            enabled: true,
            host: "10.0.0.8".into(),
            user: "dev".into(),
            port: Some(2202),
            identity_file: "~/.ssh/id_test".into(),
            remote_cwd: "~/workspace/project".into(),
        };
        let agent = AgentProfile {
            id: "a1".into(),
            name: "Remote Claude".into(),
            role: "Remote".into(),
            provider: AgentProvider::Claude,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: "sonnet".into(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: Some(ssh.clone()),
            codex_cloud: None,
            created_at_ms: 0,
        };
        let rt_cfg = RuntimeOverridesConfig::default();
        let spec = build_ssh_provider_command(&agent, &ssh, "hello prompt", None, &[], &rt_cfg)
            .expect("ssh spec");
        assert!(spec.args.contains(&"-T".to_string()));
        assert!(spec.args.contains(&"BatchMode=yes".to_string()));
        assert!(spec.args.contains(&"2202".to_string()));
        assert!(spec.args.contains(&"dev@10.0.0.8".to_string()));
        let remote_cmd = spec.args.last().unwrap();
        assert!(remote_cmd.contains("cd \"$HOME/\"'workspace/project'"));
        assert!(remote_cmd.contains("'--model' 'sonnet'"));
        assert!(remote_cmd.contains("'--output-format' 'stream-json'"));
        assert!(remote_cmd.contains("'--verbose'"));
        assert_eq!(spec.stream_protocol, StreamProtocol::ClaudeCursorStreamJson);
        assert_eq!(spec.stdin_payload.as_deref(), Some("hello prompt"));
    }

    #[test]
    fn parses_remote_snapshot_and_detects_hash_changes() {
        let raw_before = concat!(
            "HEAD:1111111\n",
            "STATUS_START\n",
            "1 .M N... 100644 100644 100644 aaaa aaaa src/app.ts\n",
            "1 .M N... 100644 100644 100644 bbbb bbbb src/untouched.ts\n",
            "STATUS_END\n",
            "HASH\t1111aaaa\tsrc/app.ts\n",
            "HASH\t2222bbbb\tsrc/untouched.ts\n",
        );
        let raw_after = concat!(
            "HEAD:1111111\n",
            "STATUS_START\n",
            "1 .M N... 100644 100644 100644 aaaa aaaa src/app.ts\n",
            "1 .M N... 100644 100644 100644 bbbb bbbb src/untouched.ts\n",
            "? src/new_remote.ts\n",
            "STATUS_END\n",
            "HASH\t9999cccc\tsrc/app.ts\n",
            "HASH\t2222bbbb\tsrc/untouched.ts\n",
        );
        let before = parse_remote_snapshot_output(raw_before);
        let after = parse_remote_snapshot_output(raw_after);
        let changed: Vec<String> = diff_snapshot_entries(&before.entries, &after.entries)
            .into_iter()
            .collect();
        assert_eq!(changed, vec!["src/app.ts", "src/new_remote.ts"]);
    }

    #[test]
    fn extracts_npm_package_name_from_windows_shims() {
        let scoped = r#"& "%_prog%"  "%dp0%\node_modules\@openai\codex\bin\codex" %*"#;
        assert_eq!(
            extract_npm_package_from_shim(scoped).as_deref(),
            Some("@openai/codex")
        );
        let unscoped = r#"& "$basedir/node_modules/opencode-ai/bin/opencode.js" $args"#;
        assert_eq!(
            extract_npm_package_from_shim(unscoped).as_deref(),
            Some("opencode-ai")
        );
    }

    #[test]
    fn compares_semver_and_dated_versions_accurately() {
        assert!(is_version_newer(Some("0.0.13"), "0.1.7"));
        assert!(is_version_newer(Some("v1.9.0"), "1.10.0"));
        assert!(!is_version_newer(Some("0.1.7"), "0.1.7"));
        assert!(!is_version_newer(Some("1.10.0"), "1.9.0"));
        assert!(is_version_newer(Some("2026.10.14-941492e"), "2026.12.04-3564be9"));
    }

    #[test]
    fn headless_provider_args_include_auto_approval_and_respect_overrides() {
        let rt_cfg = RuntimeOverridesConfig::default();
        let base_ssh = SshTargetConfig {
            enabled: true,
            host: "dev-box".into(),
            user: String::new(),
            port: None,
            identity_file: String::new(),
            remote_cwd: "/data/project".into(),
        };
        let cursor_agent = AgentProfile {
            id: "c1".into(),
            name: "Cursor".into(),
            role: "Dev".into(),
            provider: AgentProvider::Cursor,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: String::new(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: Some(base_ssh.clone()),
            codex_cloud: None,
            created_at_ms: 0,
        };
        let spec = build_ssh_provider_command(&cursor_agent, &base_ssh, "hi", None, &[], &rt_cfg)
            .unwrap();
        let remote_cmd = spec.args.last().unwrap();
        assert!(remote_cmd.contains("'--force'"));
        assert!(remote_cmd.contains("'--trust'"));
        assert!(remote_cmd.contains("'--approve-mcps'"));
        assert!(remote_cmd.contains("'--output-format' 'stream-json'"));

        // Explicit --mode=plan skips --force so read-only mode is preserved
        let mut plan_agent = cursor_agent.clone();
        plan_agent.extra_args = "--mode=plan".into();
        let plan_spec =
            build_ssh_provider_command(&plan_agent, &base_ssh, "hi", None, &[], &rt_cfg).unwrap();
        let plan_cmd = plan_spec.args.last().unwrap();
        assert!(!plan_cmd.contains("'--force'"));
        assert!(plan_cmd.contains("'--mode=plan'"));

        // Official Codex gets --json + resume support + --skip-git-repo-check
        let mut codex_agent = cursor_agent.clone();
        codex_agent.provider = AgentProvider::Codex;
        let codex_spec = build_ssh_provider_command(
            &codex_agent,
            &base_ssh,
            "hi",
            Some("thread-abc"),
            &[],
            &rt_cfg,
        )
        .unwrap();
        let codex_cmd = codex_spec.args.last().unwrap();
        assert!(codex_cmd.contains("'exec' 'resume'"));
        assert!(codex_cmd.contains("'--json'"));
        assert!(codex_cmd.contains("'thread-abc' '-'"));
        assert_eq!(codex_spec.stream_protocol, StreamProtocol::CodexJsonl);

        // Claude uses claude binary with stream-json + --resume flags
        let mut claude_agent = cursor_agent.clone();
        claude_agent.provider = AgentProvider::Claude;
        claude_agent.model = "sonnet".into();
        let claude_spec = build_ssh_provider_command(
            &claude_agent,
            &base_ssh,
            "hi",
            Some("sess-42"),
            &[],
            &rt_cfg,
        )
        .unwrap();
        let claude_cmd = claude_spec.args.last().unwrap();
        assert!(claude_cmd.contains("command -v 'claude'"));
        assert!(claude_cmd.contains("'--output-format' 'stream-json' '--verbose'"));
        assert!(claude_cmd.contains("'--dangerously-skip-permissions'"));
        assert!(claude_cmd.contains("'--resume' 'sess-42'"));
        assert!(claude_spec.preview.contains("claude -p"));

        // CodeBuddy uses codebuddy binary with stream-json + --resume + auto-skip permissions
        let mut cb_agent = cursor_agent.clone();
        cb_agent.provider = AgentProvider::Codebuddy;
        cb_agent.model = "primary-model".into();
        let cb_spec = build_ssh_provider_command(
            &cb_agent,
            &base_ssh,
            "hi",
            Some("cb-sess-9"),
            &[],
            &rt_cfg,
        )
        .unwrap();
        let cb_cmd = cb_spec.args.last().unwrap();
        assert!(cb_cmd.contains("command -v 'codebuddy'"));
        assert!(cb_cmd.contains("'--output-format' 'stream-json' '--verbose'"));
        assert!(cb_cmd.contains("'--dangerously-skip-permissions'"));
        assert!(cb_cmd.contains("'--resume' 'cb-sess-9'"));
        assert!(cb_cmd.contains("'--model' 'primary-model'"));
        assert!(cb_spec.preview.contains("codebuddy -p"));

        // CodeBuddy --help model parser extracts live model IDs
        let sample_help = "  --model <model>  Currently supported: (default-model, primary-model, gpt-5.6-sol,\n                   glm-5.3, kimi-k3)";
        let (cb_models, cb_default) = parse_codebuddy_help_models(sample_help).expect("cb models");
        assert_eq!(cb_models.len(), 5);
        assert_eq!(cb_default.as_deref(), Some("default-model"));
        assert_eq!(cb_models[2].id, "gpt-5.6-sol");
    }

    #[test]
    fn decodes_structured_stream_json_for_claude_cursor_codex_and_gemini() {
        // 1. Cursor / Claude
        let mut dec = StreamLineDecoder::new(StreamProtocol::ClaudeCursorStreamJson);
        let ev1 = dec.decode_line(r#"{"type":"system","subtype":"init","session_id":"sid-cursor-1"}"#);
        assert_eq!(ev1.session_id.as_deref(), Some("sid-cursor-1"));
        assert!(ev1.lines.is_empty());

        let ev2 = dec.decode_line(
            r#"{"type":"assistant","message":{"content":[{"type":"text","text":"Line 1\nLine 2"},{"type":"tool_use","name":"Edit"}]}}"#,
        );
        assert_eq!(ev2.lines.len(), 3);
        assert_eq!(ev2.lines[0], ("stdout", "Line 1".into()));
        assert_eq!(ev2.lines[1], ("stdout", "Line 2".into()));
        assert_eq!(ev2.lines[2], ("system", "⚙ 调用工具: Edit".into()));

        // Result does not duplicate already-streamed assistant text
        let ev3 = dec.decode_line(r#"{"type":"result","result":"Line 1\nLine 2","session_id":"sid-cursor-1"}"#);
        assert!(ev3.lines.is_empty());

        // Cursor tool_call skips hookAdditionalContexts metadata and extracts real tool + target hint
        let ev_tool = dec.decode_line(
            r#"{"type":"tool_call","subtype":"started","tool_call":{"hookAdditionalContexts":[],"readToolCall":{"args":{"path":"src/core/Planner.ts"}}}}"#,
        );
        assert_eq!(
            ev_tool.lines,
            vec![("system", "⚙ 调用工具: read: src/core/Planner.ts".into())]
        );

        // 2. Codex JSONL
        let mut codex_dec = StreamLineDecoder::new(StreamProtocol::CodexJsonl);
        let c1 = codex_dec.decode_line(r#"{"type":"thread.started","thread_id":"th-999"}"#);
        assert_eq!(c1.session_id.as_deref(), Some("th-999"));
        let c2 = codex_dec.decode_line(
            r#"{"type":"item.completed","item":{"type":"agent_message","text":"Done!\nVerified."}}"#,
        );
        assert_eq!(
            c2.lines,
            vec![("stdout", "Done!".into()), ("stdout", "Verified.".into())]
        );

        // 3. Gemini delta stream-json
        let mut gem_dec = StreamLineDecoder::new(StreamProtocol::GeminiStreamJson);
        let g1 = gem_dec.decode_line(r#"{"type":"init","session_id":"gem-7"}"#);
        assert_eq!(g1.session_id.as_deref(), Some("gem-7"));
        let g2 = gem_dec.decode_line(
            r#"{"type":"message","role":"assistant","content":"Hello ","delta":true}"#,
        );
        assert!(g2.lines.is_empty());
        let g3 = gem_dec.decode_line(
            r#"{"type":"message","role":"assistant","content":"World\nNext","delta":true}"#,
        );
        assert_eq!(g3.lines, vec![("stdout", "Hello World".into())]);
        let g4 = gem_dec.finish();
        assert_eq!(g4.lines, vec![("stdout", "Next".into())]);
    }

    #[test]
    fn resolves_comment_routing_with_note_fresh_and_mentions() {
        let agents = vec![
            AgentProfile {
                id: "ag-1".into(),
                name: "Coder".into(),
                role: "Dev".into(),
                provider: AgentProvider::Claude,
                avatar_color: "sky".into(),
                instructions: String::new(),
                model: String::new(),
                custom_command: String::new(),
                extra_args: String::new(),
                auto_move_to_review: true,
                ssh: None,
                codex_cloud: None,
                created_at_ms: 0,
            },
            AgentProfile {
                id: "ag-2".into(),
                name: "Reviewer".into(),
                role: "QA".into(),
                provider: AgentProvider::Cursor,
                avatar_color: "violet".into(),
                instructions: String::new(),
                model: String::new(),
                custom_command: String::new(),
                extra_args: String::new(),
                auto_move_to_review: false,
                ssh: None,
                codex_cloud: None,
                created_at_ms: 0,
            },
        ];
        let issue = Issue {
            id: "iss-1".into(),
            identifier: "TASK-1".into(),
            workspace_id: None,
            title: "Test".into(),
            description: String::new(),
            status: IssueStatus::InReview,
            priority: IssuePriority::Medium,
            assignee_type: Some("agent".into()),
            assignee_id: Some("ag-1".into()),
            labels: Vec::new(),
            supervisor_agent_id: None,
            position: 1000.0,
            attachments: Vec::new(),
            comments: Vec::new(),
            activities: Vec::new(),
            archived: false,
            archived_at_ms: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        };

        // Plain comment auto-routes to assigned Agent
        let p1 = resolve_comment_dispatch(&issue, &agents, "按钮间距再收紧一点", None, None, false)
            .expect("should auto-route to assigned agent");
        assert_eq!(p1.agent_id, "ag-1");
        assert_eq!(p1.trigger, "comment");
        assert!(!p1.fresh_session);

        // /note never triggers
        assert!(resolve_comment_dispatch(&issue, &agents, "/note 备忘一下", None, None, false).is_none());

        // trigger_agent = Some(false) never triggers
        assert!(resolve_comment_dispatch(&issue, &agents, "普通评论", Some(false), None, false).is_none());

        // @mention overrides assigned Agent
        let p2 = resolve_comment_dispatch(&issue, &agents, "@Reviewer 帮我复查", None, None, false)
            .expect("should route to mentioned agent");
        assert_eq!(p2.agent_id, "ag-2");
        assert_eq!(p2.trigger, "mention");

        // /fresh forces a new session
        let p3 = resolve_comment_dispatch(&issue, &agents, "/fresh 换个思路重写", None, None, false)
            .expect("should route with fresh session");
        assert!(p3.fresh_session);
        assert!(p3.prompt_note.contains("换个思路重写"));
        assert!(!p3.prompt_note.contains("/fresh"));
    }

    #[test]
    fn detached_remote_launch_and_watch_scripts_are_well_formed() {
        let ssh = SshTargetConfig {
            enabled: true,
            host: "10.0.0.42".into(),
            port: Some(22),
            user: "dev".into(),
            identity_file: String::new(),
            remote_cwd: "~/project".into(),
        };
        let agent = AgentProfile {
            id: "ag-remote".into(),
            name: "Remote Claude".into(),
            role: "Engineer".into(),
            provider: AgentProvider::Claude,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: "claude-sonnet".into(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: Some(ssh.clone()),
            codex_cloud: None,
            created_at_ms: 0,
        };

        let rt_cfg = RuntimeOverridesConfig::default();
        let (launch, preview, proto) = build_detached_remote_launch_script(
            &agent,
            &ssh,
            ".megacook-runs/arun-1",
            Some("sess-abc-123"),
            &[],
            &rt_cfg,
        )
        .expect("should build launch script");

        assert_eq!(proto, StreamProtocol::ClaudeCursorStreamJson);
        assert_eq!(StreamProtocol::from_str(proto.as_str()), proto);
        assert!(preview.contains("[detached]"));
        assert!(launch.contains("nohup setsid sh"));
        assert!(launch.contains("echo $$ > \"$RDIR/pgid\""));
        assert!(launch.contains("mv \"$RDIR/exit_code.tmp\" \"$RDIR/exit_code\""));
        assert!(launch.contains("printf 'LAUNCHED:%s\\n'"));
        assert!(launch.contains("--resume"));
        assert!(launch.contains("sess-abc-123"));

        let watch = build_detached_remote_watch_script(".megacook-runs/arun-1", 128, 16);
        assert!(watch.contains("O=128"));
        assert!(watch.contains("E=16"));
        assert!(watch.contains("DONE:%s"));
        assert!(watch.contains("DEAD"));
        assert!(watch.contains("MISSING"));
    }

    #[test]
    fn consume_detached_watch_stream_reassembles_split_lines_and_tracks_exact_offsets() {
        use std::io::Cursor;

        // First stdout frame splits a JSONL line mid-line; second frame completes it + adds another.
        let part1 = "{\"type\":\"system\",\"ses";
        let part2 = "sion_id\":\"s1\"}\n{\"type\":\"result\",\"result\":\"ok\"}\n";
        let err1 = "warn line\n";
        let payload = format!(
            "O:{}\n{}E:{}\n{}O:{}\n{}DONE:0\n",
            part1.len(),
            part1,
            err1.len(),
            err1,
            part2.len(),
            part2
        );

        let mut reader = Cursor::new(payload.into_bytes());
        let mut o_off: u64 = 100;
        let mut e_off: u64 = 20;
        let mut received: Vec<(String, String, u64, u64)> = Vec::new();

        let outcome = consume_detached_watch_stream(&mut reader, &mut o_off, &mut e_off, |s, line, o, e| {
            received.push((s.to_string(), line, o, e));
        });

        assert_eq!(outcome, DetachedWatchOutcome::Finished(0));
        assert_eq!(received.len(), 3);
        assert_eq!(received[0].0, "stderr");
        assert_eq!(received[0].1, "warn line");
        assert_eq!(received[1].0, "stdout");
        assert_eq!(received[1].1, "{\"type\":\"system\",\"session_id\":\"s1\"}");
        assert_eq!(received[2].0, "stdout");
        assert_eq!(received[2].1, "{\"type\":\"result\",\"result\":\"ok\"}");
        assert_eq!(o_off, 100 + (part1.len() + part2.len()) as u64);
        assert_eq!(e_off, 20 + err1.len() as u64);

        // Disconnecting mid-line MUST NOT advance offset past the last newline,
        // so reconnecting replays the incomplete line cleanly!
        let partial = "line1\nincomplete_json";
        let disc_payload = format!("O:{}\n{}", partial.len(), partial);
        let mut r2 = Cursor::new(disc_payload.into_bytes());
        let mut o2: u64 = 0;
        let mut e2: u64 = 0;
        let mut lines2: Vec<String> = Vec::new();
        let out2 = consume_detached_watch_stream(&mut r2, &mut o2, &mut e2, |_s, l, _, _| {
            lines2.push(l);
        });
        assert_eq!(out2, DetachedWatchOutcome::Disconnected);
        assert_eq!(lines2, vec!["line1".to_string()]);
        assert_eq!(o2, "line1\n".len() as u64);
    }

    #[test]
    fn build_agent_prompt_omits_redundant_boilerplate_and_deduplicates_note() {
        let mut agent = AgentProfile {
            id: "ag-1".into(),
            name: "Coder".into(),
            role: "Engineer".into(),
            provider: AgentProvider::Cursor,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: String::new(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: None,
            codex_cloud: None,
            created_at_ms: 0,
        };
        let mut issue = Issue {
            id: "iss-1".into(),
            identifier: "TASK-1".into(),
            workspace_id: None,
            title: "修复状态同步延迟".into(),
            description: "断线重连后客户端状态存在偏差".into(),
            status: IssueStatus::InProgress,
            priority: IssuePriority::High,
            assignee_type: Some("agent".into()),
            assignee_id: Some("ag-1".into()),
            labels: vec!["Backend".into()],
            supervisor_agent_id: None,
            position: 1000.0,
            attachments: Vec::new(),
            comments: Vec::new(),
            activities: Vec::new(),
            archived: false,
            archived_at_ms: None,
            created_at_ms: 0,
            updated_at_ms: 0,
        };

        let minimal = build_agent_prompt(&agent, &issue, None, false);
        assert_eq!(minimal, "修复状态同步延迟\n\n断线重连后客户端状态存在偏差");

        // Custom instructions are forwarded only when explicitly provided
        agent.instructions = "只改 TypeScript 文件".into();
        let with_custom = build_agent_prompt(&agent, &issue, None, false);
        assert_eq!(
            with_custom,
            "只改 TypeScript 文件\n\n修复状态同步延迟\n\n断线重连后客户端状态存在偏差"
        );

        // `/fresh` omits historical comments completely so the new session truly starts clean
        agent.instructions.clear();
        issue.comments.push(IssueComment {
            id: "c0".into(),
            author_type: "agent".into(),
            author_id: "ag-1".into(),
            author_name: "Coder".into(),
            body: "旧对话很长的报告".repeat(400),
            attachments: Vec::new(),
            run_id: Some("r1".into()),
            created_at_ms: 1,
        });
        issue.comments.push(IssueComment {
            id: "c1".into(),
            author_type: "human".into(),
            author_id: "dev".into(),
            author_name: "Developer".into(),
            body: "/fresh 换个思路实现".into(),
            attachments: Vec::new(),
            run_id: None,
            created_at_ms: 2,
        });
        let fresh_prompt = build_agent_prompt(&agent, &issue, Some("换个思路实现"), true);
        assert_eq!(
            fresh_prompt,
            "修复状态同步延迟\n\n断线重连后客户端状态存在偏差\n\n换个思路实现"
        );
        assert!(!fresh_prompt.contains("旧对话很长的报告"));

        // Non-fresh cross-agent handoff caps verbose history and avoids duplicating the trailing note
        let handoff_prompt = build_agent_prompt(&agent, &issue, Some("换个思路实现"), false);
        assert!(handoff_prompt.contains("…（已截断）"));
        assert!(handoff_prompt.contains("[Developer]: 换个思路实现"));
        assert_eq!(handoff_prompt.matches("换个思路实现").count(), 1);
        assert!(handoff_prompt.chars().count() < 2200);

        // Resume prompt forwards user message directly
        assert_eq!(build_resume_prompt(&issue, Some("加个单测")), "加个单测");
        assert_eq!(build_resume_prompt(&issue, None), "换个思路实现");
    }

    #[test]
    fn legacy_issue_and_run_deserialize_without_supervisor_fields() {
        let legacy_issue = r#"{
            "id": "i1",
            "identifier": "TASK-99",
            "title": "旧版任务",
            "description": "",
            "status": "todo",
            "priority": "medium",
            "assigneeType": "agent",
            "assigneeId": "ag-1",
            "position": 1000.0,
            "verifyTaskId": "build-ts",
            "createdAtMs": 1,
            "updatedAtMs": 2
        }"#;
        let parsed: Issue = serde_json::from_str(legacy_issue).expect("legacy issue must parse");
        assert_eq!(parsed.supervisor_agent_id, None);
        assert!(!parsed.archived);

        let legacy_run = r#"{
            "runId": "r1",
            "issueId": "i1",
            "issueIdentifier": "TASK-99",
            "agentId": "ag-1",
            "agentName": "Coder",
            "provider": "cursor",
            "trigger": "manual",
            "status": "succeeded",
            "startedAtMs": 1,
            "endedAtMs": 2,
            "exitCode": 0,
            "summary": "ok"
        }"#;
        let run: AgentRun = serde_json::from_str(legacy_run).expect("legacy run must parse");
        assert_eq!(run.phase, None);
        assert_eq!(run.round, None);
    }

    #[test]
    fn parse_supervisor_verdict_handles_fenced_raw_and_errors() {
        let fenced = vec![
            "审阅完成，结果如下：".to_string(),
            "```json".to_string(),
            r#"{"verdict":"PASS","summary":"改动聚焦且 TS 编译通过","feedback":"","questions":[]}"#.to_string(),
            "```".to_string(),
        ];
        let v1 = parse_supervisor_verdict(&fenced).expect("fenced json");
        assert_eq!(v1.verdict, SupervisorDecision::Pass);
        assert_eq!(v1.summary, "改动聚焦且 TS 编译通过");
        assert_eq!(v1.feedback, None);

        let raw = vec![
            r#"前置说明 {"verdict":"iterate","summary":"缺少空值保护","feedback":"在 line 42 增加判空"}"#.to_string(),
        ];
        let v2 = parse_supervisor_verdict(&raw).expect("raw json");
        assert_eq!(v2.verdict, SupervisorDecision::Iterate);
        assert_eq!(v2.feedback.as_deref(), Some("在 line 42 增加判空"));

        let escalate = vec![
            r#"{"verdict":"ESCALATE","summary":"交互行为存在歧义","questions":["弹窗是否允许 ESC 关闭？","是否保留旧快捷键？"]}"#.to_string(),
        ];
        let v3 = parse_supervisor_verdict(&escalate).expect("escalate json");
        assert_eq!(v3.verdict, SupervisorDecision::Escalate);
        assert_eq!(v3.questions.len(), 2);

        assert!(parse_supervisor_verdict(&[]).is_err());
        assert!(parse_supervisor_verdict(&["没有 JSON 的纯文本".into()]).is_err());
        assert!(parse_supervisor_verdict(&[r#"{"verdict":"MAYBE","summary":"x"}"#.into()]).is_err());
    }

    #[test]
    fn readonly_supervisor_profile_enforces_provider_readonly_flags() {
        let make = |provider: AgentProvider, extra: &str| AgentProfile {
            id: "sup".into(),
            name: "Reviewer".into(),
            role: "Review".into(),
            provider,
            avatar_color: "emerald".into(),
            instructions: String::new(),
            model: String::new(),
            custom_command: String::new(),
            extra_args: extra.into(),
            auto_move_to_review: false,
            ssh: None,
            codex_cloud: None,
            created_at_ms: 0,
        };

        let cur = build_readonly_supervisor_profile(&make(AgentProvider::Cursor, ""));
        assert!(cur.extra_args.contains("--mode=ask"));
        let (cur_args, _, _) =
            build_standard_provider_args(&cur, split_shell_args(&cur.extra_args), None, &[]);
        assert!(!cur_args.iter().any(|a| a == "--force"));

        let codex = build_readonly_supervisor_profile(&make(AgentProvider::Codex, ""));
        assert!(codex.extra_args.contains("--sandbox read-only"));
        let (codex_args, _, _) =
            build_standard_provider_args(&codex, split_shell_args(&codex.extra_args), None, &[]);
        assert!(codex_args.iter().any(|a| a == "read-only"));
        assert!(!codex_args
            .iter()
            .any(|a| a == "--dangerously-bypass-approvals-and-sandbox"));

        let claude = build_readonly_supervisor_profile(&make(AgentProvider::Claude, ""));
        assert!(claude.extra_args.contains("--permission-mode plan"));
        let (claude_args, _, _) =
            build_standard_provider_args(&claude, split_shell_args(&claude.extra_args), None, &[]);
        assert!(!claude_args
            .iter()
            .any(|a| a == "--dangerously-skip-permissions"));
    }

    #[test]
    fn truncate_chars_is_utf8_safe_for_chinese_text() {
        let s = "中文字符截断安全测试";
        assert_eq!(truncate_chars(s, 10), s);
        let cut = truncate_chars(s, 4);
        assert!(cut.starts_with("中文字符"));
        assert!(cut.contains("已截断"));
    }

    #[test]
    fn codex_cloud_builds_official_cli_args_and_isolates_sessions_per_env() {
        let mut agent = AgentProfile {
            id: "codex-cloud-1".into(),
            name: "Codex Cloud Worker".into(),
            role: "Cloud Coder".into(),
            provider: AgentProvider::Codex,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: "gpt-6.3-astra".into(),
            custom_command: String::new(),
            extra_args: "-c model_reasoning_effort=high -c service_tier=fast --sandbox workspace-write --full-auto --ephemeral --ask-for-approval never --color always".into(),
            auto_move_to_review: true,
            ssh: None,
            codex_cloud: Some(CodexCloudConfig {
                enabled: true,
                env_id: "env_prod_ue5".into(),
                label: "UE5 主云机".into(),
            }),
            created_at_ms: 0,
        };

        // 1. New turn on named Cloud env: includes --cloud, --env, --json, -m; strips local-only flags.
        let (args, preview, proto) =
            build_standard_provider_args(&agent, split_shell_args(&agent.extra_args), None, &[]);
        assert_eq!(proto, StreamProtocol::CodexJsonl);
        assert_eq!(
            args,
            vec![
                "exec",
                "--cloud",
                "--env",
                "env_prod_ue5",
                "--json",
                "-m",
                "gpt-6.3-astra",
                "--effort",
                "high",
                "--color",
                "always",
                "-",
            ]
        );
        assert!(preview.contains("codex exec --cloud --env env_prod_ue5 --json"));
        assert!(preview.contains("--effort high"));
        assert!(preview.contains("沿用云端设置"));
        assert_eq!(agent_host_key(&agent), "cloud:env_prod_ue5");

        // 2. Resumed turn on Cloud env: MUST omit --env and -m per Codex 0.175+ CLI rules.
        let (resume_args, resume_preview, resume_proto) = build_standard_provider_args(
            &agent,
            split_shell_args(&agent.extra_args),
            Some("019d0000-1111-2222-3333-444455556666"),
            &[],
        );
        assert_eq!(resume_proto, StreamProtocol::CodexJsonl);
        assert_eq!(
            resume_args,
            vec![
                "exec",
                "--cloud",
                "resume",
                "--json",
                "--effort",
                "high",
                "--color",
                "always",
                "019d0000-1111-2222-3333-444455556666",
                "-",
            ]
        );
        assert!(!resume_args.iter().any(|a| a == "--env" || a == "-m"));
        assert!(resume_preview.contains("codex exec --cloud resume"));
        assert!(resume_preview.contains("--effort high"));

        for extra in [
            "--effort=xhigh --service-tier fast -c model_reasoning_effort=low",
            "--config=model_reasoning_effort=low --effort xhigh --service-tier=fast",
        ] {
            let (args, _, _) = build_standard_provider_args(&agent, split_shell_args(extra), None, &[]);
            assert_eq!(&args[7..], ["--effort", "xhigh", "-"]);
        }

        // 3. Default single Cloud env (empty env_id) omits --env and isolates under cloud:default.
        agent.codex_cloud = Some(CodexCloudConfig {
            enabled: true,
            env_id: String::new(),
            label: "默认云主机".into(),
        });
        let (default_args, _, _) =
            build_standard_provider_args(&agent, Vec::new(), None, &[]);
        assert_eq!(
            default_args,
            vec!["exec", "--cloud", "--json", "-m", "gpt-6.3-astra", "-"]
        );
        assert_eq!(agent_host_key(&agent), "cloud:default");

        // 4. Local Codex resume omits --sandbox workspace-write so codex exec resume won't fail.
        agent.codex_cloud = None;
        assert_eq!(agent_host_key(&agent), "local");
        let (local_resume_args, _, _) =
            build_standard_provider_args(&agent, Vec::new(), Some("thread-local-1"), &[]);
        assert!(!local_resume_args.iter().any(|a| a == "--sandbox"));
        assert!(local_resume_args.iter().any(|a| a == "resume"));
    }

    #[test]
    fn image_attachments_base64_roundtrip_and_codex_cli_forwarding() {
        // Pure-std base64 roundtrip across all padding lengths (0, 1, 2 bytes remainder)
        for sample in [b"".as_slice(), b"a", b"ab", b"abc", b"\x89PNG\r\n\x1a\n\x00\xff\xfe"] {
            let encoded = super::base64_encode(sample);
            let decoded = super::base64_decode(&encoded).expect("decode must succeed");
            assert_eq!(decoded, sample);
        }

        // SaveImageAttachmentRequest accepts `fileName`, legacy `name`, and omitted name
        let r_fn: super::SaveImageAttachmentRequest = serde_json::from_str(
            r#"{"fileName":"a.png","mimeType":"image/png","dataBase64":"YWJj"}"#,
        )
        .expect("deserialize fileName");
        assert_eq!(r_fn.file_name, "a.png");
        let r_name: super::SaveImageAttachmentRequest = serde_json::from_str(
            r#"{"name":"b.png","mimeType":"image/png","dataBase64":"YWJj"}"#,
        )
        .expect("deserialize alias name");
        assert_eq!(r_name.file_name, "b.png");
        let r_omit: super::SaveImageAttachmentRequest =
            serde_json::from_str(r#"{"mimeType":"image/png","dataBase64":"YWJj"}"#)
                .expect("deserialize omitted fileName");
        assert_eq!(r_omit.file_name, "");
        let att_rt: super::ImageAttachment = serde_json::from_str(
            r#"{"id":"i1","name":"legacy.png","mimeType":"image/png","path":"C:\\a.png"}"#,
        )
        .expect("deserialize legacy ImageAttachment");
        assert_eq!(att_rt.file_name, "legacy.png");
        let att_json = serde_json::to_string(&att_rt).expect("serialize ImageAttachment");
        assert!(att_json.contains("\"fileName\":\"legacy.png\""));

        // Codex CLI attaches -i <path> for both new exec and exec resume
        let codex = AgentProfile {
            id: "codex-img".into(),
            name: "Codex".into(),
            role: "Dev".into(),
            provider: AgentProvider::Codex,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: String::new(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: None,
            codex_cloud: None,
            created_at_ms: 0,
        };
        let imgs = vec![
            r"C:\tmp\shot1.png".to_string(),
            r"C:\tmp\shot2.jpg".to_string(),
        ];
        let (exec_args, _, _) = build_standard_provider_args(&codex, Vec::new(), None, &imgs);
        assert!(exec_args.windows(2).any(|w| w == ["-i", r"C:\tmp\shot1.png"]));
        assert!(exec_args.windows(2).any(|w| w == ["-i", r"C:\tmp\shot2.jpg"]));

        let (resume_args, _, _) =
            build_standard_provider_args(&codex, Vec::new(), Some("th-1"), &imgs);
        assert!(resume_args.windows(2).any(|w| w == ["-i", r"C:\tmp\shot1.png"]));
        assert!(resume_args.ends_with(&["th-1".to_string(), "-".to_string()]));

        // Non-Codex prompt augmentation appends readable image paths
        let augmented = super::append_image_paths_to_prompt("修复这个对齐问题", &imgs);
        assert!(augmented.contains("修复这个对齐问题"));
        assert!(augmented.contains(r"- C:\tmp\shot1.png"));
        assert!(augmented.contains(r"- C:\tmp\shot2.jpg"));
    }

    #[test]
    fn file_diff_path_validation_blocks_traversal_and_truncates_large_diffs() {
        assert!(super::is_safe_workspace_rel_path("src/core/App.ts"));
        assert!(!super::is_safe_workspace_rel_path("../secret.txt"));
        assert!(!super::is_safe_workspace_rel_path("a/../../b"));
        assert!(!super::is_safe_workspace_rel_path("/etc/passwd"));
        assert!(!super::is_safe_workspace_rel_path(""));

        let (short, trunc_short) = super::truncate_diff_text("a\nb\nc", 5, 1024);
        assert_eq!(short, "a\nb\nc");
        assert!(!trunc_short);

        let (cut, trunc_cut) = super::truncate_diff_text("l1\nl2\nl3\nl4", 2, 1024);
        assert_eq!(cut, "l1\nl2");
        assert!(trunc_cut);
    }

    #[test]
    fn antigravity_cli_args_stream_decoder_and_models_parser() {
        let mut agy = AgentProfile {
            id: "agy-1".into(),
            name: "Antigravity".into(),
            role: "Dev".into(),
            provider: AgentProvider::Antigravity,
            avatar_color: "violet".into(),
            instructions: String::new(),
            model: "gemini-4-neon-high".into(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: None,
            codex_cloud: None,
            created_at_ms: 0,
        };

        // 1. Default headless args + stream-json protocol
        let (args, preview, proto) = build_standard_provider_args(&agy, Vec::new(), None, &[]);
        assert_eq!(proto, StreamProtocol::AntigravityStreamJson);
        assert_eq!(StreamProtocol::from_str(proto.as_str()), proto);
        assert_eq!(
            args,
            vec![
                "-p",
                "--output-format",
                "stream-json",
                "--dangerously-skip-permissions",
                "--model",
                "gemini-4-neon-high"
            ]
        );
        assert!(preview.starts_with("agy -p --output-format stream-json --dangerously-skip-permissions"));

        // 2. Conversation resume appends --conversation <id> and provider enables session resume
        assert!(super::provider_supports_session_resume(&AgentProvider::Antigravity));
        let (resume_args, _, _) =
            build_standard_provider_args(&agy, Vec::new(), Some("conv-xyz-123"), &[]);
        assert!(resume_args.windows(2).any(|w| w == ["--conversation", "conv-xyz-123"]));

        // 3. Readonly supervisor profile injects --mode plan and omits --dangerously-skip-permissions
        let ro = super::build_readonly_supervisor_profile(&agy);
        assert!(ro.extra_args.contains("--mode plan"));
        let ro_extra = split_shell_args(&ro.extra_args);
        let (ro_args, _, _) = build_standard_provider_args(&ro, ro_extra, None, &[]);
        assert!(!ro_args.iter().any(|a| a == "--dangerously-skip-permissions"));
        assert!(ro_args.windows(2).any(|w| w == ["--mode", "plan"]));

        // 4. StreamLineDecoder parses Antigravity NDJSON events
        let mut dec = StreamLineDecoder::new(StreamProtocol::AntigravityStreamJson);
        let ev1 = dec.decode_line(r#"{"event":"text_delta","conversation_id":"conv-42","delta":"Hello "}"#);
        assert_eq!(ev1.session_id.as_deref(), Some("conv-42"));
        assert!(ev1.lines.is_empty());

        let ev2 = dec.decode_line(r#"{"event":"text_delta","delta":"world\nLine 2"}"#);
        assert_eq!(ev2.lines, vec![("stdout", "Hello world".to_string())]);

        let ev3 = dec.decode_line(r#"{"event":"tool_call","name":"read_file"}"#);
        assert_eq!(
            ev3.lines,
            vec![
                ("stdout", "Line 2".to_string()),
                ("system", "⚙ 调用工具: read_file".to_string())
            ]
        );

        let ev4 = dec.decode_line(r#"{"event":"error","message":"rate limited"}"#);
        assert_eq!(ev4.lines, vec![("stderr", "rate limited".to_string())]);

        // 5. `agy models` parser handles tab-separated output and default detection
        let sample = "gemini-4-neon-high\tGemini 4 Neon (High Reasoning - Default)\ngemini-4-hydrogen\tGemini 4 Hydrogen\n";
        let (models, default_id) = super::parse_antigravity_models_text(sample).expect("parsed");
        assert_eq!(models.len(), 2);
        assert_eq!(default_id.as_deref(), Some("gemini-4-neon-high"));
        assert!(models[0].is_default);
        assert_eq!(models[1].id, "gemini-4-hydrogen");

        // 6. ACP launch spec uses `agy acp`
        agy.ssh = None;
        let runtimes = vec![super::RuntimeInfo {
            provider: AgentProvider::Antigravity,
            display_name: "Antigravity".into(),
            command_name: "agy".into(),
            available: true,
            resolved_path: Some(r"C:\Users\dev\AppData\Local\agy\bin\agy.exe".into()),
            version_hint: Some("1.0.0".into()),
        }];
        let acp_spec = crate::acp::resolve_acp_launch_spec(&agy, &runtimes).expect("acp spec");
        assert_eq!(acp_spec.args, vec!["acp"]);
        assert!(acp_spec.preview.contains("agy acp"));
    }

    #[test]
    fn quota_exhaustion_detection_and_reset_time_parsing() {
        use super::AgentRunStatus;
        use crate::models::LogLine;
        let mk = |seq: u64, stream: &str, text: &str| LogLine {
            seq,
            timestamp_ms: 0,
            stream: stream.into(),
            text: text.into(),
        };
        // Fixed UTC epoch: 2026-06-15T12:00:00Z
        let now_secs = super::days_from_civil(2026, 6, 15) * 86_400 + 12 * 3600;
        let now_epoch_ms = (now_secs as u64) * 1000;

        // 1. Claude-style 5-hour limit with clock time
        let claude_logs = vec![mk(1, "stderr", "5-hour limit reached · resets 3pm")];
        let det = super::detect_quota_exhaustion(&claude_logs, now_epoch_ms, 1).expect("detected");
        assert!(det.parsed_reset_time);
        // Deterministic clock check at local 14:00:00 -> resets 3pm = 1h + 45s (<= 6h)
        let clock_ms = super::parse_clock_reset_wait_ms_with_now(
            "5-hour limit reached · resets 3pm",
            now_epoch_ms,
            14 * 3600,
        )
        .expect("parsed");
        assert_eq!(clock_ms, 3600 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);
        assert!(clock_ms <= super::QUOTA_MAX_WAIT_MS);
        // Deterministic clock check at local 22:00:00 -> next 3pm = 17h + 45s (> 6h)
        let next_day_ms = super::parse_clock_reset_wait_ms_with_now(
            "5-hour limit reached · resets 3pm",
            now_epoch_ms,
            22 * 3600,
        )
        .expect("parsed");
        assert_eq!(next_day_ms, 17 * 3600 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);
        assert!(next_day_ms > super::QUOTA_MAX_WAIT_MS);

        // 2. Clock time with explicit UTC timezone
        let utc_logs = vec![mk(1, "stderr", "Usage limit reached. Resets at 15:30 UTC")];
        let det_utc = super::detect_quota_exhaustion(&utc_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_utc.parsed_reset_time);
        assert!(!det_utc.exceeds_max_wait);
        assert_eq!(det_utc.wait_ms, (3 * 3600 + 30 * 60) * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        // 3. Relative durations ("Try again in 2h 15m" and "Retry-After: 120")
        let rel_logs = vec![mk(1, "stderr", "Rate limit exceeded. Try again in 2h 15m")];
        let det_rel = super::detect_quota_exhaustion(&rel_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_rel.parsed_reset_time);
        assert!(!det_rel.exceeds_max_wait);
        assert_eq!(det_rel.wait_ms, (2 * 3600 + 15 * 60) * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        let retry_after_logs = vec![mk(1, "stderr", "HTTP 429 Too Many Requests; Retry-After: 120")];
        let det_ra = super::detect_quota_exhaustion(&retry_after_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_ra.parsed_reset_time);
        assert_eq!(det_ra.wait_ms, 120 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        // 4. ISO-8601 timestamp
        let iso_logs = vec![mk(1, "stderr", "Quota exceeded, resets at 2026-06-15T14:00:00Z")];
        let det_iso = super::detect_quota_exhaustion(&iso_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_iso.parsed_reset_time);
        assert!(!det_iso.exceeds_max_wait);
        assert_eq!(det_iso.wait_ms, 2 * 3600 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        // 5. Weekly cap & >6h wait guard
        let weekly_logs = vec![mk(1, "stderr", "Weekly limit reached, resets in 4 days")];
        let det_wk = super::detect_quota_exhaustion(&weekly_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_wk.exceeds_max_wait);

        let monday_logs = vec![mk(1, "stderr", "Usage limit reached · resets Monday")];
        let det_mon = super::detect_quota_exhaustion(&monday_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_mon.exceeds_max_wait);

        // 6. Quota error without timestamp falls back to 10m / 20m / 30m backoff
        let bare_logs = vec![mk(1, "stderr", "Error 429: Too Many Requests")];
        let d1 = super::detect_quota_exhaustion(&bare_logs, now_epoch_ms, 1).expect("detected");
        let d2 = super::detect_quota_exhaustion(&bare_logs, now_epoch_ms, 2).expect("detected");
        let d3 = super::detect_quota_exhaustion(&bare_logs, now_epoch_ms, 3).expect("detected");
        assert!(!d1.parsed_reset_time);
        assert_eq!(d1.wait_ms, 10 * 60_000);
        assert_eq!(d2.wait_ms, 20 * 60_000);
        assert_eq!(d3.wait_ms, 30 * 60_000);

        // 7. Normal build error containing "429" must NOT trigger quota wait
        let build_err = vec![mk(1, "stdout", "TypeScript error TS2345 on line 429")];
        assert!(super::detect_quota_exhaustion(&build_err, now_epoch_ms, 1).is_none());

        // 8. AgentRunStatus::WaitingQuota serde roundtrip & backward compatibility
        let status_json = serde_json::to_string(&AgentRunStatus::WaitingQuota).expect("ser");
        assert_eq!(status_json, "\"waiting_quota\"");

        // 9. Codex "try again at 11:22 PM." error message parsing + 240-char reason budget
        let codex_msg = "✖ Codex App Server 执行异常: You’ve hit your usage limit. Upgrade to Pro (https://chatgpt.com/explore/pro), visit https://chatgpt.com/settings/usage to purchase more credits or try again at 11:22 PM.";
        let codex_logs = vec![mk(1, "stderr", codex_msg)];
        let det_codex = super::detect_quota_exhaustion(&codex_logs, now_epoch_ms, 1).expect("detected");
        assert!(det_codex.parsed_reset_time);
        assert!(det_codex.reason.contains("11:22 PM"));
        let codex_wait = super::parse_clock_reset_wait_ms_with_now(
            &codex_msg.to_ascii_lowercase(),
            now_epoch_ms,
            23 * 3600 + 2 * 60, // 23:02:00 local -> 20m to 23:22:00 + 45s buffer
        )
        .expect("parsed codex clock time");
        assert_eq!(codex_wait, 20 * 60 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        // 10. Structured quota hint precedence and fallback behaviors
        let bare_quota_logs = vec![mk(1, "stderr", "Usage limit reached")];
        let structured_reset = super::StructuredQuotaHint {
            reset_at_ms: Some(now_epoch_ms + 1350 * 1000),
            is_weekly_cap: false,
            source: "Codex account/rateLimits/read (5h窗口, 100% 已用)".into(),
            confirmed_quota_error: true,
        };
        let det_struct = super::detect_quota_exhaustion_with_hint(
            &bare_quota_logs,
            now_epoch_ms,
            1,
            Some(&structured_reset),
        )
        .expect("detected");
        assert!(det_struct.parsed_reset_time);
        assert!(!det_struct.exceeds_max_wait);
        assert_eq!(det_struct.wait_ms, 1350 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);

        let weekly_hint = super::StructuredQuotaHint {
            reset_at_ms: Some(now_epoch_ms + 86_400 * 2 * 1000),
            is_weekly_cap: true,
            source: "Codex account/rateLimits/read (7d窗口, 100% 已用)".into(),
            confirmed_quota_error: true,
        };
        let det_wk_hint = super::detect_quota_exhaustion_with_hint(
            &[],
            now_epoch_ms,
            1,
            Some(&weekly_hint),
        )
        .expect("confirmed structured error triggers even without log keyword");
        assert!(det_wk_hint.parsed_reset_time);
        assert!(det_wk_hint.exceeds_max_wait);

        let no_ts_hint = super::StructuredQuotaHint {
            reset_at_ms: None,
            is_weekly_cap: false,
            source: "usageLimitExceeded".into(),
            confirmed_quota_error: true,
        };
        let det_fallback_text = super::detect_quota_exhaustion_with_hint(
            &codex_logs,
            now_epoch_ms,
            1,
            Some(&no_ts_hint),
        )
        .expect("detected");
        assert!(det_fallback_text.parsed_reset_time);
        let det_fallback_backoff = super::detect_quota_exhaustion_with_hint(
            &bare_quota_logs,
            now_epoch_ms,
            1,
            Some(&no_ts_hint),
        )
        .expect("detected");
        assert!(!det_fallback_backoff.parsed_reset_time);
        assert_eq!(det_fallback_backoff.wait_ms, 10 * 60_000);
    }

    #[test]
    fn parses_antigravity_usage_json_variants_and_selects_blocking_bucket() {
        let now_ms = (super::days_from_civil(2026, 12, 23) * 86_400 + 15 * 3600) as u64 * 1000;

        // 1. Direct { "groups": [...] } schema: gemini-5h exhausted, weekly 72% remaining
        let direct = r#"{
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "buckets": [
                        { "bucketId": "gemini-weekly", "window": "weekly", "remainingFraction": 0.72, "resetTime": "2026-12-28T15:00:00Z" },
                        { "bucketId": "gemini-5h", "window": "5h", "remainingFraction": 0.0, "resetTime": "2026-12-23T17:30:00Z" }
                    ]
                },
                {
                    "displayName": "Claude and GPT models",
                    "buckets": [
                        { "bucketId": "3p-5h", "window": "5h", "remainingFraction": 1.0, "resetTime": "1970-01-01T00:00:00Z" }
                    ]
                }
            ]
        }"#;
        let hint = super::parse_antigravity_usage_json(direct, "gemini-4-neon-high", now_ms)
            .expect("parsed gemini-5h");
        let expected_5h = (super::days_from_civil(2026, 12, 23) * 86_400 + 17 * 3600 + 30 * 60) as u64 * 1000;
        assert_eq!(hint.reset_at_ms, Some(expected_5h));
        assert!(!hint.is_weekly_cap);
        assert!(hint.confirmed_quota_error);
        assert!(hint.source.contains("gemini-5h"));

        // 2. Nested { "command": { "data": { "groups": [...] } } } with both 5h and weekly exhausted -> picks weekly
        let nested = r#"{
            "command": {
                "data": {
                    "groups": [
                        {
                            "name": "Gemini Models",
                            "buckets": [
                                { "id": "5-hour", "window": "18000s", "remaining_fraction": 0.0, "reset_time": "2026-12-23T16:00:00Z" },
                                { "id": "weekly", "window": "604800s", "remaining_fraction": 0.0, "reset_time": "2026-12-27T08:00:00Z" }
                            ]
                        }
                    ]
                }
            }
        }"#;
        let hint_wk = super::parse_antigravity_usage_json(nested, "gemini-4-carbon-high", now_ms)
            .expect("parsed weekly");
        let expected_wk = (super::days_from_civil(2026, 12, 27) * 86_400 + 8 * 3600) as u64 * 1000;
        assert_eq!(hint_wk.reset_at_ms, Some(expected_wk));
        assert!(hint_wk.is_weekly_cap);

        // 3. Third-party model selects 3p bucket over gemini bucket, ignores sentinel & disabled buckets
        let multi = r#"{
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "buckets": [
                        { "bucketId": "gemini-5h", "remainingFraction": 0.0, "resetTime": "2026-12-23T16:00:00Z" }
                    ]
                },
                {
                    "displayName": "Claude and GPT models",
                    "buckets": [
                        { "bucketId": "3p-weekly", "remainingFraction": 0.0, "resetTime": "2026-12-30T00:00:00Z", "disabled": true },
                        { "bucketId": "3p-5h-old", "remainingFraction": 0.0, "resetTime": "1970-01-01T00:00:00Z" },
                        { "bucketId": "3p-5h", "remainingFraction": 0.0, "resetTime": "2026-12-23T18:15:00Z" }
                    ]
                }
            ]
        }"#;
        let hint_3p = super::parse_antigravity_usage_json(multi, "claude-sonnet-4-5", now_ms)
            .expect("parsed 3p-5h");
        let expected_3p = (super::days_from_civil(2026, 12, 23) * 86_400 + 18 * 3600 + 15 * 60) as u64 * 1000;
        assert_eq!(hint_3p.reset_at_ms, Some(expected_3p));
        assert!(!hint_3p.is_weekly_cap);
        assert!(hint_3p.source.contains("3p-5h"));

        // 4. Plenty remaining (85%) -> None so transient RPM 429 doesn't lock onto unrelated bucket
        let plenty = r#"{
            "groups": [
                {
                    "displayName": "Gemini Models",
                    "buckets": [
                        { "bucketId": "gemini-5h", "remainingFraction": 0.85, "resetTime": "2026-12-23T19:00:00Z" }
                    ]
                }
            ]
        }"#;
        assert!(super::parse_antigravity_usage_json(plenty, "gemini-4-neon-high", now_ms).is_none());

        // 5. NDJSON stream-json output with banner line still parses cleanly
        let ndjson = "Checking quota...\n{\"type\":\"init\"}\n{\"command\":{\"data\":{\"groups\":[{\"displayName\":\"Gemini Models\",\"buckets\":[{\"bucketId\":\"gemini-5h\",\"remainingFraction\":0.0,\"resetTime\":\"2026-12-23T17:30:00Z\"}]}]}}}\n{\"type\":\"result\"}\n";
        let hint_ndjson = super::parse_antigravity_usage_json(ndjson, "gemini-4-neon-high", now_ms)
            .expect("parsed ndjson");
        assert_eq!(hint_ndjson.reset_at_ms, Some(expected_5h));

        // 6. End-to-end with detect_quota_exhaustion_with_hint
        let det = super::detect_quota_exhaustion_with_hint(&[], now_ms, 1, Some(&hint))
            .expect("detected via structured hint");
        assert!(det.parsed_reset_time);
        assert!(!det.exceeds_max_wait);
        assert_eq!(
            det.wait_ms,
            (expected_5h - now_ms) + super::QUOTA_SAFETY_BUFFER_MS
        );
    }

    #[test]
    fn parses_embedded_json_resets_at_and_resets_in_seconds_from_router_logs() {
        let now_secs: u64 = 1_798_042_727; // 2026-12-23T16:18:47Z
        let now_ms = now_secs * 1000;
        let mk = |seq: u64, stream: &str, text: &str| crate::models::LogLine {
            seq,
            timestamp_ms: now_ms,
            stream: stream.into(),
            text: text.into(),
        };

        // Exact Codex tool router log line with escaped JSON quotes
        let raw_line = r#"[2m2026-12-23T16:18:46.842703Z[0m [31mERROR[0m [2mcodex_core::tools::router[0m[2m:[0m [3merror[0m[2m=[0mimage generation failed: http 429 Too Many Requests: Some("{\"error\":{\"type\":\"usage_limit_reached\",\"message\":\"The usage limit has been reached\",\"plan_type\":\"plus\",\"resets_at\":1798057799,\"eligible_promo\":null,\"limit_window_minutes\":null,\"resets_in_seconds\":15072}}")"#;
        let det = super::detect_quota_exhaustion(&[mk(1, "stderr", raw_line)], now_ms, 1)
            .expect("detected");
        assert!(det.parsed_reset_time);
        assert_eq!(
            det.wait_ms,
            (1_798_057_799 - now_secs) * 1000 + super::QUOTA_SAFETY_BUFFER_MS
        );

        // Fallback to resets_in_seconds when resets_at is in the past / absent
        let rel_only = r#"http 429 Too Many Requests: Some("{\"error\":{\"type\":\"usage_limit_reached\",\"resets_at\":1700000000,\"resets_in_seconds\":15072}}")"#;
        let det_rel = super::detect_quota_exhaustion(&[mk(1, "stderr", rel_only)], now_ms, 1)
            .expect("detected rel");
        assert!(det_rel.parsed_reset_time);
        assert_eq!(det_rel.wait_ms, 15_072 * 1000 + super::QUOTA_SAFETY_BUFFER_MS);
    }

    #[test]
    fn resolve_existing_runtime_path_prefers_existing_file_and_survives_stale_path() {
        let tmp_file = std::env::temp_dir().join(format!(
            "megacook-rt-test-{}.exe",
            std::process::id()
        ));
        std::fs::write(&tmp_file, b"ok").expect("write tmp");
        let tmp_str = tmp_file.to_string_lossy().to_string();
        let cfg = crate::project_config::RuntimeOverridesConfig::default();

        // Existing cached path is returned directly
        let rts = vec![super::RuntimeInfo {
            provider: super::AgentProvider::Custom,
            display_name: "Custom".into(),
            command_name: "nonexistent-megacook-cli-xyz".into(),
            available: true,
            resolved_path: Some(tmp_str.clone()),
            version_hint: None,
        }];
        assert_eq!(
            super::resolve_existing_runtime_path(&super::AgentProvider::Custom, &rts, &cfg),
            Some(tmp_str)
        );

        // Stale non-existent path falls back gracefully without crashing
        let _ = std::fs::remove_file(&tmp_file);
        let stale = r"C:\Program Files\WindowsApps\OpenAI.Codex_0.0.0.0_deleted\app\resources\codex.exe";
        let rts_stale = vec![super::RuntimeInfo {
            provider: super::AgentProvider::Custom,
            display_name: "Custom".into(),
            command_name: "nonexistent-megacook-cli-xyz".into(),
            available: true,
            resolved_path: Some(stale.to_string()),
            version_hint: None,
        }];
        assert_eq!(
            super::resolve_existing_runtime_path(&super::AgentProvider::Custom, &rts_stale, &cfg),
            Some(stale.to_string())
        );
    }

    #[test]
    fn bind_agent_to_workspace_handles_local_ssh_and_codex_cloud_rules() {
        let mk_agent = |provider: super::AgentProvider| super::AgentProfile {
            id: "a1".into(),
            name: "Worker".into(),
            role: "Dev".into(),
            provider,
            avatar_color: "sky".into(),
            instructions: String::new(),
            model: String::new(),
            custom_command: String::new(),
            extra_args: String::new(),
            auto_move_to_review: true,
            ssh: None,
            codex_cloud: None,
            created_at_ms: 0,
        };

        let mut ws = crate::models::WorkspaceSnapshot {
            workspace_id: "ws-1".into(),
            workspace_name: "Demo".into(),
            workspace_color: "sky".into(),
            workspace_target: crate::models::WorkspaceTarget::Local {
                root_path: r"D:\RepoA".into(),
                ue_root_override: None,
                project_config_path: None,
            },
            project_root: r"D:\RepoA".into(),
            uproject_name: None,
            ue_root: String::new(),
            ue_auto_detected: false,
            engine_association: None,
            project_config_source: None,
            project_config: crate::project_config::ProjectConfig::default(),
            health: crate::models::WorkspaceHealth {
                has_uproject: false,
                has_unreal_editor: false,
                has_ubt: false,
                has_ts_package: false,
                has_git: false,
                has_svn: false,
                editor_running: false,
            },
            git: crate::models::GitStatusInfo::default(),
            svn: crate::models::SvnStatusInfo::default(),
        };

        // Local workspace accepts any global agent & clears ssh/cloud
        let cursor_agent = mk_agent(super::AgentProvider::Cursor);
        let bound_local = super::bind_agent_to_workspace(&cursor_agent, &ws).expect("local ok");
        assert!(bound_local.ssh.is_none());
        assert!(bound_local.codex_cloud.is_none());

        // SSH workspace projects its SSH target onto any global agent
        ws.workspace_target = crate::models::WorkspaceTarget::Ssh {
            host: "dev-box".into(),
            user: "ubuntu".into(),
            port: Some(2222),
            identity_file: String::new(),
            remote_cwd: "/srv/app".into(),
        };
        let bound_ssh = super::bind_agent_to_workspace(&cursor_agent, &ws).expect("ssh ok");
        let ssh = bound_ssh.ssh.expect("ssh attached");
        assert!(ssh.enabled);
        assert_eq!(ssh.host, "dev-box");
        assert_eq!(ssh.port, Some(2222));
        assert_eq!(ssh.remote_cwd, "/srv/app");

        // Codex Cloud workspace rejects non-Codex agent and binds Codex agent
        ws.workspace_target = crate::models::WorkspaceTarget::CodexCloud {
            env_id: "env_123".into(),
            label: "CloudBox".into(),
        };
        assert!(!super::is_agent_compatible_with_workspace(&cursor_agent, &ws));
        assert!(super::bind_agent_to_workspace(&cursor_agent, &ws).is_err());

        let codex_agent = mk_agent(super::AgentProvider::Codex);
        assert!(super::is_agent_compatible_with_workspace(&codex_agent, &ws));
        let bound_cloud = super::bind_agent_to_workspace(&codex_agent, &ws).expect("cloud ok");
        let cloud = bound_cloud.codex_cloud.expect("cloud attached");
        assert!(cloud.enabled);
        assert_eq!(cloud.env_id, "env_123");
        assert_eq!(cloud.label, "CloudBox");
    }
}
