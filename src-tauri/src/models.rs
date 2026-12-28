use crate::project_config::ProjectConfig;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceConfig {
    pub project_root: Option<String>,
    pub ue_root_override: Option<String>,
    #[serde(default)]
    pub project_config_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum WorkspaceTarget {
    #[serde(rename_all = "camelCase")]
    Local {
        root_path: String,
        #[serde(default)]
        ue_root_override: Option<String>,
        #[serde(default)]
        project_config_path: Option<String>,
    },
    #[serde(rename_all = "camelCase")]
    Ssh {
        host: String,
        #[serde(default)]
        user: String,
        #[serde(default)]
        port: Option<u16>,
        #[serde(default)]
        identity_file: String,
        #[serde(default)]
        remote_cwd: String,
    },
    #[serde(rename_all = "camelCase")]
    CodexCloud {
        #[serde(default)]
        env_id: String,
        #[serde(default)]
        label: String,
    },
}

impl WorkspaceTarget {
    pub fn is_local(&self) -> bool {
        matches!(self, WorkspaceTarget::Local { .. })
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceEntry {
    pub id: String,
    pub name: String,
    #[serde(default = "default_workspace_color")]
    pub color: String,
    #[serde(default)]
    pub pinned: bool,
    pub target: WorkspaceTarget,
    #[serde(default)]
    pub created_at_ms: u64,
    #[serde(default)]
    pub last_used_at_ms: u64,
}

fn default_workspace_color() -> String {
    "sky".into()
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceRegistryState {
    pub active_workspace_id: String,
    #[serde(default)]
    pub workspaces: Vec<WorkspaceEntry>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceListResponse {
    pub active_workspace_id: String,
    pub workspaces: Vec<WorkspaceEntry>,
    pub snapshots: Vec<WorkspaceSnapshot>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SaveWorkspaceRequest {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub color: Option<String>,
    #[serde(default)]
    pub pinned: Option<bool>,
    pub target: WorkspaceTarget,
    #[serde(default)]
    pub activate: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GitStatusInfo {
    pub available: bool,
    pub branch: String,
    pub short_sha: String,
    pub last_subject: String,
    pub dirty_count: usize,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SvnConflictEntry {
    pub path: String,
    pub kind: String, // "text" | "property" | "tree" | "mixed"
    pub detail: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SvnStatusInfo {
    pub available: bool,
    pub revision: String,
    pub url: String,
    pub last_author: String,
    pub last_date: String,
    #[serde(default)]
    pub conflicts: Vec<SvnConflictEntry>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceHealth {
    pub has_uproject: bool,
    pub has_unreal_editor: bool,
    pub has_ubt: bool,
    pub has_ts_package: bool,
    pub has_git: bool,
    pub has_svn: bool,
    pub editor_running: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkspaceSnapshot {
    pub workspace_id: String,
    pub workspace_name: String,
    pub workspace_color: String,
    pub workspace_target: WorkspaceTarget,
    pub project_root: String,
    pub ue_root: String,
    pub ue_auto_detected: bool,
    pub engine_association: Option<String>,
    pub uproject_name: Option<String>,
    pub project_config: ProjectConfig,
    pub project_config_source: Option<String>,
    pub health: WorkspaceHealth,
    pub git: GitStatusInfo,
    pub svn: SvnStatusInfo,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskCategory {
    Core,
    Pipeline,
    Launch,
    Script,
    Build,
    Maintenance,
    BatScript,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskMode {
    Foreground,
    Detached,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskParamDef {
    pub key: String,
    pub label: String,
    pub placeholder: String,
    pub default_value: String,
    pub kind: String, // "text" | "boolean"
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskDefinition {
    pub id: String,
    pub name: String,
    pub description: String,
    pub category: TaskCategory,
    pub mode: TaskMode,
    pub source_bat: Option<String>,
    pub command_preview: String,
    pub conflict_group: Option<String>,
    pub requires_ue: bool,
    pub params: Vec<TaskParamDef>,
    pub step_labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskCatalogResponse {
    pub tasks: Vec<TaskDefinition>,
    pub discovered_bats: Vec<TaskDefinition>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RunTaskRequest {
    pub task_id: String,
    #[serde(default)]
    pub params: HashMap<String, String>,
    #[serde(default)]
    pub workspace_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum TaskRunStatus {
    Running,
    Succeeded,
    Failed,
    Cancelled,
    Launched,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub seq: u64,
    pub timestamp_ms: u64,
    pub stream: String, // "stdout" | "stderr" | "system"
    pub text: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TaskRunSummary {
    pub run_id: String,
    #[serde(default)]
    pub workspace_id: Option<String>,
    #[serde(default)]
    pub workspace_name: Option<String>,
    pub task_id: String,
    pub task_name: String,
    pub status: TaskRunStatus,
    pub started_at_ms: u64,
    pub ended_at_ms: Option<u64>,
    pub exit_code: Option<i32>,
    pub current_step: usize,
    pub total_steps: usize,
    pub current_step_label: String,
    pub logs: Vec<LogLine>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
pub enum TaskStreamEvent {
    #[serde(rename_all = "camelCase")]
    RunStarted { run: TaskRunSummary },
    #[serde(rename_all = "camelCase")]
    StepChanged {
        run_id: String,
        step_index: usize,
        total_steps: usize,
        label: String,
    },
    #[serde(rename_all = "camelCase")]
    LogAppended { run_id: String, line: LogLine },
    #[serde(rename_all = "camelCase")]
    RunFinished {
        run_id: String,
        status: TaskRunStatus,
        exit_code: Option<i32>,
        ended_at_ms: u64,
    },
}
