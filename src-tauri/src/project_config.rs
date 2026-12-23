use crate::models::{TaskCategory, TaskMode, TaskParamDef};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub const PROJECT_CONFIG_FILENAME: &str = ".megacook.json";
pub const USER_PROJECT_CONFIG_FILENAME: &str = "project.config.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectConfig {
    #[serde(default = "default_app_title")]
    pub app_title: String,
    #[serde(default)]
    pub project_name: String,
    #[serde(default = "default_issue_prefix")]
    pub issue_prefix: String,
    #[serde(default = "default_remote_runs_dir")]
    pub remote_runs_dir: String,
    #[serde(default)]
    pub default_project_candidates: Vec<String>,
    #[serde(default = "default_preset_labels")]
    pub preset_labels: Vec<String>,
    #[serde(default)]
    pub defaults: ProjectAgentDefaults,
    #[serde(default)]
    pub engine: EngineConfig,
    #[serde(default)]
    pub vcs: VcsConfig,
    #[serde(default)]
    pub guardrails: GuardrailConfig,
    #[serde(default)]
    pub runtimes: RuntimeOverridesConfig,
    #[serde(default)]
    pub custom_tasks: Vec<CustomTaskConfig>,
}

impl Default for ProjectConfig {
    fn default() -> Self {
        Self {
            app_title: default_app_title(),
            project_name: String::new(),
            issue_prefix: default_issue_prefix(),
            remote_runs_dir: default_remote_runs_dir(),
            default_project_candidates: Vec::new(),
            preset_labels: default_preset_labels(),
            defaults: ProjectAgentDefaults::default(),
            engine: EngineConfig::default(),
            vcs: VcsConfig::default(),
            guardrails: GuardrailConfig::default(),
            runtimes: RuntimeOverridesConfig::default(),
            custom_tasks: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectAgentDefaults {
    #[serde(default = "default_coder_name")]
    pub coder_name: String,
    #[serde(default = "default_coder_role")]
    pub coder_role: String,
    #[serde(default = "default_reviewer_name")]
    pub reviewer_name: String,
    #[serde(default = "default_reviewer_role")]
    pub reviewer_role: String,
    #[serde(default = "default_coder_instructions")]
    pub coder_instructions: String,
    #[serde(default = "default_agent_instructions")]
    pub default_instructions: String,
    #[serde(default)]
    pub sample_issues: Vec<SampleIssueConfig>,
}

impl Default for ProjectAgentDefaults {
    fn default() -> Self {
        Self {
            coder_name: default_coder_name(),
            coder_role: default_coder_role(),
            reviewer_name: default_reviewer_name(),
            reviewer_role: default_reviewer_role(),
            coder_instructions: default_coder_instructions(),
            default_instructions: default_agent_instructions(),
            sample_issues: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SampleIssueConfig {
    pub title: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub labels: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EngineConfig {
    /// None = auto-enable when a `.uproject` exists under projectRoot
    #[serde(default)]
    pub enabled: Option<bool>,
    /// Optional explicit `.uproject` filename (auto-discovers first `*.uproject` if omitted)
    #[serde(default)]
    pub uproject_file: Option<String>,
    /// Optional UBT Editor target name (defaults to `<uprojectStem>Editor`)
    #[serde(default)]
    pub editor_target: Option<String>,
    /// Optional UBT Game target name (defaults to `<uprojectStem>`)
    #[serde(default)]
    pub game_target: Option<String>,
    /// Optional UBT Server target name (defaults to `<uprojectStem>Server`)
    #[serde(default)]
    pub server_target: Option<String>,
    /// Optional fallback search paths for the engine directory
    #[serde(default)]
    pub engine_candidates: Vec<String>,
    /// Relative directory containing TypeScript package.json (default: "TypeScript")
    #[serde(default = "default_ts_dir")]
    pub typescript_dir: String,
    /// Relative path to generated engine `.d.ts` file (default: "Typing/ue/ue.d.ts")
    #[serde(default = "default_type_def_file")]
    pub type_def_file: String,
    /// Optional relative path to TS version manifest used as CompileScript baseline
    #[serde(default)]
    pub ts_versions_file: Option<String>,
    /// Optional HTTP endpoint exposed by a running editor for fast typing generation,
    /// e.g. "http://127.0.0.1:8080/api/gen-types"
    #[serde(default)]
    pub editor_typing_endpoint: Option<String>,
    /// Optional JSON payload sent to `editor_typing_endpoint`
    #[serde(default)]
    pub editor_typing_payload: Option<String>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            enabled: None,
            uproject_file: None,
            editor_target: None,
            game_target: None,
            server_target: None,
            engine_candidates: Vec::new(),
            typescript_dir: default_ts_dir(),
            type_def_file: default_type_def_file(),
            ts_versions_file: None,
            editor_typing_endpoint: None,
            editor_typing_payload: None,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VcsConfig {
    /// When true, SVN updates auto-resolve & exclude `Plugins/**/Binaries/Win64` binary conflicts
    #[serde(default)]
    pub svn_auto_exclude_plugin_win64: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GuardrailConfig {
    /// Lowercase normalized path fragments that agents are forbidden from modifying
    #[serde(default = "default_protected_path_fragments")]
    pub protected_path_fragments: Vec<String>,
}

impl Default for GuardrailConfig {
    fn default() -> Self {
        Self {
            protected_path_fragments: default_protected_path_fragments(),
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RuntimeOverridesConfig {
    /// Extra/preferred CLI binary names per provider key ("cursor", "codex", "antigravity", "claude", "gemini", "codebuddy", "opencode")
    #[serde(default)]
    pub cli_candidates: HashMap<String, Vec<String>>,
    /// Scoped npm registry overrides, e.g. { "@my-org/": "https://registry.example.com/" }
    #[serde(default)]
    pub npm_registry_by_scope: HashMap<String, String>,
    /// Optional shell command overrides for remote SSH CLI self-update per provider key
    #[serde(default)]
    pub remote_update_commands: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTaskConfig {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default = "default_task_category")]
    pub category: TaskCategory,
    #[serde(default = "default_task_mode")]
    pub mode: TaskMode,
    #[serde(default)]
    pub source_bat: Option<String>,
    #[serde(default)]
    pub command_preview: Option<String>,
    #[serde(default)]
    pub conflict_group: Option<String>,
    #[serde(default)]
    pub requires_ue: bool,
    #[serde(default)]
    pub params: Vec<TaskParamDef>,
    #[serde(default)]
    pub steps: Vec<CustomTaskStepConfig>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CustomTaskStepConfig {
    pub label: String,
    pub program: String,
    #[serde(default)]
    pub args: Vec<String>,
    #[serde(default)]
    pub cwd: Option<String>,
    #[serde(default)]
    pub env: HashMap<String, String>,
    #[serde(default)]
    pub detached: bool,
}

fn default_app_title() -> String {
    "MegaCook".into()
}

fn default_issue_prefix() -> String {
    "TASK".into()
}

fn default_remote_runs_dir() -> String {
    ".megacook-runs".into()
}

fn default_preset_labels() -> Vec<String> {
    vec![
        "Feature".into(),
        "Bug".into(),
        "Refactor".into(),
        "TypeScript".into(),
        "Backend".into(),
        "UI".into(),
        "Config".into(),
        "Review".into(),
    ]
}

fn default_coder_name() -> String {
    "Workspace Coder".into()
}

fn default_coder_role() -> String {
    "Full-Stack / Code Agent".into()
}

fn default_reviewer_name() -> String {
    "Code Reviewer".into()
}

fn default_reviewer_role() -> String {
    "Code Review & Quality Audit Agent".into()
}

fn default_coder_instructions() -> String {
    "你是当前项目的研发 Agent。改动前先阅读相关源码与类型定义；避免无谓修改无关文件，保持深模块设计，并在回复末尾给出清晰的变更与验证说明。".into()
}

fn default_agent_instructions() -> String {
    "你是当前项目的研发 Agent。先阅读相关代码与类型定义再动手修改，保持深模块设计，并在回复末尾给出清晰的变更与验证说明。".into()
}

fn default_ts_dir() -> String {
    "TypeScript".into()
}

fn default_type_def_file() -> String {
    "Typing/ue/ue.d.ts".into()
}

fn default_protected_path_fragments() -> Vec<String> {
    vec!["/unrealengine/".into(), "/engine/source/".into()]
}

fn default_task_category() -> TaskCategory {
    TaskCategory::Maintenance
}

fn default_task_mode() -> TaskMode {
    TaskMode::Foreground
}

/// Resolve and load `ProjectConfig` using priority order:
/// 1. Explicit `explicit_config_path` (if provided and readable)
/// 2. `<project_root>/.megacook.json`
/// 3. `<config_dir>/project.config.json`
/// 4. Built-in generic defaults
pub fn load_project_config(
    explicit_config_path: Option<&str>,
    project_root: Option<&Path>,
    config_dir: &Path,
) -> (ProjectConfig, Option<String>) {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(p) = explicit_config_path.map(str::trim).filter(|s| !s.is_empty()) {
        candidates.push(PathBuf::from(p));
    }
    if let Some(root) = project_root {
        candidates.push(root.join(PROJECT_CONFIG_FILENAME));
    }
    candidates.push(config_dir.join(USER_PROJECT_CONFIG_FILENAME));

    for path in candidates {
        if let Ok(raw) = fs::read_to_string(&path) {
            if let Ok(mut parsed) = serde_json::from_str::<ProjectConfig>(&raw) {
                sanitize_project_config(&mut parsed);
                return (parsed, Some(path.to_string_lossy().to_string()));
            }
        }
    }

    (ProjectConfig::default(), None)
}

fn sanitize_project_config(cfg: &mut ProjectConfig) {
    if cfg.app_title.trim().is_empty() {
        cfg.app_title = default_app_title();
    }
    let clean_prefix: String = cfg
        .issue_prefix
        .trim()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '_' || *c == '-')
        .collect();
    cfg.issue_prefix = if clean_prefix.is_empty() {
        default_issue_prefix()
    } else {
        clean_prefix.to_ascii_uppercase()
    };
    if cfg.remote_runs_dir.trim().is_empty() {
        cfg.remote_runs_dir = default_remote_runs_dir();
    }
    if cfg.preset_labels.is_empty() {
        cfg.preset_labels = default_preset_labels();
    }
    if cfg.engine.typescript_dir.trim().is_empty() {
        cfg.engine.typescript_dir = default_ts_dir();
    }
    if cfg.engine.type_def_file.trim().is_empty() {
        cfg.engine.type_def_file = default_type_def_file();
    }
}

/// Discover the `.uproject` file inside `project_root`.
/// Honors `engine.uproject_file` if explicitly configured, otherwise scans `project_root` for `*.uproject`.
pub fn discover_uproject_filename(project_root: &Path, engine: &EngineConfig) -> Option<String> {
    if let Some(explicit) = engine
        .uproject_file
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if project_root.join(explicit).is_file() {
            return Some(explicit.to_string());
        }
    }

    let entries = fs::read_dir(project_root).ok()?;
    let mut matches: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if path.is_file()
                && path
                    .extension()
                    .and_then(|ext| ext.to_str())
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("uproject"))
            {
                path.file_name()?.to_str().map(|s| s.to_string())
            } else {
                None
            }
        })
        .collect();
    matches.sort();
    matches.into_iter().next()
}

pub fn derive_project_stem(uproject_name: Option<&str>, project_root: &Path) -> String {
    if let Some(name) = uproject_name {
        if let Some(stem) = Path::new(name).file_stem().and_then(|s| s.to_str()) {
            if !stem.trim().is_empty() {
                return stem.trim().to_string();
            }
        }
    }
    project_root
        .file_name()
        .and_then(|s| s.to_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "Project".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_project_config_is_generic_and_desensitized() {
        let cfg = ProjectConfig::default();
        assert_eq!(cfg.app_title, "MegaCook");
        assert_eq!(cfg.issue_prefix, "TASK");
        assert_eq!(cfg.remote_runs_dir, ".megacook-runs");
        assert!(cfg.custom_tasks.is_empty());
        assert!(cfg.runtimes.npm_registry_by_scope.is_empty());
    }

    #[test]
    fn deserializes_partial_json_and_fills_defaults() {
        let raw = r#"{
            "appTitle": "Demo Studio",
            "issuePrefix": "demo",
            "engine": {
                "uprojectFile": "DemoGame.uproject",
                "editorTarget": "DemoGameEditor"
            },
            "customTasks": [
                {
                    "id": "custom-lint",
                    "name": "Run Custom Lint",
                    "category": "maintenance",
                    "steps": [
                        {
                            "label": "Lint",
                            "program": "npm.cmd",
                            "args": ["run", "lint"]
                        }
                    ]
                }
            ]
        }"#;
        let mut parsed: ProjectConfig = serde_json::from_str(raw).expect("valid config json");
        sanitize_project_config(&mut parsed);
        assert_eq!(parsed.app_title, "Demo Studio");
        assert_eq!(parsed.issue_prefix, "DEMO");
        assert_eq!(parsed.remote_runs_dir, ".megacook-runs");
        assert_eq!(parsed.engine.uproject_file.as_deref(), Some("DemoGame.uproject"));
        assert_eq!(parsed.custom_tasks.len(), 1);
        assert_eq!(parsed.custom_tasks[0].id, "custom-lint");
    }
}
