use crate::models::{
    GitStatusInfo, SaveWorkspaceRequest, SvnConflictEntry, SvnStatusInfo, WorkspaceConfig,
    WorkspaceEntry, WorkspaceHealth, WorkspaceListResponse, WorkspaceRegistryState,
    WorkspaceSnapshot, WorkspaceTarget,
};
use crate::project_config::{
    discover_uproject_filename, load_project_config, ProjectConfig,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const WORKSPACE_COLORS: &[&str] = &[
    "sky", "emerald", "violet", "amber", "rose", "cyan", "indigo", "orange",
];

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

#[derive(Clone)]
pub struct WorkspaceManager {
    config_dir: Arc<PathBuf>,
    registry_path: Arc<PathBuf>,
    registry: Arc<Mutex<WorkspaceRegistryState>>,
}

impl WorkspaceManager {
    pub fn new(config_dir: PathBuf) -> Self {
        let registry_path = config_dir.join("workspaces.json");
        let legacy_path = config_dir.join("workspace.json");

        let mut registry = load_registry(&registry_path).unwrap_or_else(|| {
            let legacy_cfg = load_config(&legacy_path).unwrap_or_default();
            let (bootstrap_cfg, _) = load_project_config(
                legacy_cfg.project_config_path.as_deref(),
                legacy_cfg.project_root.as_deref().map(Path::new),
                config_dir.as_path(),
            );
            let root_path = resolve_project_root(&legacy_cfg, &bootstrap_cfg);
            let now = now_ms();
            let target = WorkspaceTarget::Local {
                root_path: root_path.clone(),
                ue_root_override: normalize_opt_path(legacy_cfg.ue_root_override),
                project_config_path: normalize_opt_path(legacy_cfg.project_config_path),
            };
            let name = derive_workspace_name(&target, &config_dir);
            let entry = WorkspaceEntry {
                id: "ws-default".into(),
                name,
                color: WORKSPACE_COLORS[0].into(),
                pinned: true,
                target,
                created_at_ms: now,
                last_used_at_ms: now,
            };
            let state = WorkspaceRegistryState {
                active_workspace_id: entry.id.clone(),
                workspaces: vec![entry],
            };
            let _ = save_registry(&registry_path, &state);
            state
        });

        // Guarantee at least one workspace exists and active_workspace_id is valid
        if registry.workspaces.is_empty() {
            let now = now_ms();
            let cwd = std::env::current_dir()
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default();
            let target = WorkspaceTarget::Local {
                root_path: cwd,
                ue_root_override: None,
                project_config_path: None,
            };
            let entry = WorkspaceEntry {
                id: "ws-default".into(),
                name: derive_workspace_name(&target, &config_dir),
                color: WORKSPACE_COLORS[0].into(),
                pinned: true,
                target,
                created_at_ms: now,
                last_used_at_ms: now,
            };
            registry.active_workspace_id = entry.id.clone();
            registry.workspaces.push(entry);
            let _ = save_registry(&registry_path, &registry);
        } else if !registry
            .workspaces
            .iter()
            .any(|w| w.id == registry.active_workspace_id)
        {
            registry.active_workspace_id = registry.workspaces[0].id.clone();
            let _ = save_registry(&registry_path, &registry);
        }

        Self {
            config_dir: Arc::new(config_dir),
            registry_path: Arc::new(registry_path),
            registry: Arc::new(Mutex::new(registry)),
        }
    }

    pub fn registry_state(&self) -> WorkspaceRegistryState {
        self.registry
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn active_workspace_id(&self) -> String {
        let st = self.registry_state();
        if !st.active_workspace_id.is_empty() {
            return st.active_workspace_id;
        }
        st.workspaces
            .first()
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "ws-default".into())
    }

    pub fn default_local_workspace_id(&self) -> String {
        let st = self.registry_state();
        if let Some(active) = st
            .workspaces
            .iter()
            .find(|w| w.id == st.active_workspace_id && w.target.is_local())
        {
            return active.id.clone();
        }
        if let Some(first_local) = st.workspaces.iter().find(|w| w.target.is_local()) {
            return first_local.id.clone();
        }
        st.workspaces
            .first()
            .map(|w| w.id.clone())
            .unwrap_or_else(|| "ws-default".into())
    }

    pub fn resolve_workspace(&self, workspace_id: Option<&str>) -> WorkspaceEntry {
        let st = self.registry_state();
        if let Some(id) = workspace_id.map(str::trim).filter(|s| !s.is_empty()) {
            if let Some(found) = st.workspaces.iter().find(|w| w.id == id) {
                return found.clone();
            }
        }
        if let Some(active) = st
            .workspaces
            .iter()
            .find(|w| w.id == st.active_workspace_id)
        {
            return active.clone();
        }
        st.workspaces.into_iter().next().unwrap_or_else(|| {
            let now = now_ms();
            WorkspaceEntry {
                id: "ws-default".into(),
                name: "Workspace".into(),
                color: WORKSPACE_COLORS[0].into(),
                pinned: true,
                target: WorkspaceTarget::Local {
                    root_path: String::new(),
                    ue_root_override: None,
                    project_config_path: None,
                },
                created_at_ms: now,
                last_used_at_ms: now,
            }
        })
    }

    pub fn list_response(&self, include_svn_conflicts: bool) -> WorkspaceListResponse {
        let st = self.registry_state();
        let snapshots = st
            .workspaces
            .iter()
            .map(|entry| self.snapshot_entry(entry, include_svn_conflicts))
            .collect();
        WorkspaceListResponse {
            active_workspace_id: st.active_workspace_id,
            workspaces: st.workspaces,
            snapshots,
        }
    }

    pub fn set_active_workspace(&self, workspace_id: &str) -> Result<WorkspaceSnapshot, String> {
        let trimmed = workspace_id.trim();
        let entry = {
            let mut guard = self
                .registry
                .lock()
                .map_err(|_| "Workspace 注册表锁异常".to_string())?;
            let Some(item) = guard.workspaces.iter_mut().find(|w| w.id == trimmed) else {
                return Err(format!("未找到工作空间: {}", trimmed));
            };
            item.last_used_at_ms = now_ms();
            let cloned = item.clone();
            guard.active_workspace_id = cloned.id.clone();
            save_registry(self.registry_path.as_path(), &guard)?;
            cloned
        };
        Ok(self.snapshot_entry(&entry, true))
    }

    pub fn save_workspace(
        &self,
        req: SaveWorkspaceRequest,
    ) -> Result<(WorkspaceEntry, WorkspaceListResponse), String> {
        let normalized_target = normalize_target(req.target)?;
        let now = now_ms();
        let explicit_name = req
            .name
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let derived_name = explicit_name
            .unwrap_or_else(|| derive_workspace_name(&normalized_target, self.config_dir.as_path()));

        let saved_entry = {
            let mut guard = self
                .registry
                .lock()
                .map_err(|_| "Workspace 注册表锁异常".to_string())?;

            let entry = if let Some(edit_id) = req
                .id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                let Some(existing) = guard.workspaces.iter_mut().find(|w| w.id == edit_id) else {
                    return Err(format!("未找到工作空间: {}", edit_id));
                };
                existing.name = derived_name;
                if let Some(color) = req
                    .color
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    existing.color = color.to_string();
                }
                if let Some(pinned) = req.pinned {
                    existing.pinned = pinned;
                }
                existing.target = normalized_target;
                existing.last_used_at_ms = now;
                existing.clone()
            } else {
                // Deduplicate against existing workspace with the same target identity
                let new_key = target_identity_key(&normalized_target);
                if let Some(existing) = guard
                    .workspaces
                    .iter_mut()
                    .find(|w| target_identity_key(&w.target) == new_key)
                {
                    if req
                        .name
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                    {
                        existing.name = derived_name;
                    }
                    if let Some(color) = req
                        .color
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        existing.color = color.to_string();
                    }
                    if let Some(pinned) = req.pinned {
                        existing.pinned = pinned;
                    }
                    existing.target = normalized_target;
                    existing.last_used_at_ms = now;
                    existing.clone()
                } else {
                    let color = req
                        .color
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string())
                        .unwrap_or_else(|| pick_next_color(&guard.workspaces));
                    let id = generate_workspace_id(&guard.workspaces, now);
                    let created = WorkspaceEntry {
                        id,
                        name: derived_name,
                        color,
                        pinned: req.pinned.unwrap_or(false),
                        target: normalized_target,
                        created_at_ms: now,
                        last_used_at_ms: now,
                    };
                    guard.workspaces.push(created.clone());
                    created
                }
            };

            if req.activate || guard.active_workspace_id.is_empty() {
                guard.active_workspace_id = entry.id.clone();
            }

            save_registry(self.registry_path.as_path(), &guard)?;
            entry
        };

        Ok((saved_entry, self.list_response(true)))
    }

    pub fn delete_workspace(&self, workspace_id: &str) -> Result<WorkspaceListResponse, String> {
        let trimmed = workspace_id.trim();
        {
            let mut guard = self
                .registry
                .lock()
                .map_err(|_| "Workspace 注册表锁异常".to_string())?;
            if guard.workspaces.len() <= 1 {
                return Err("至少需要保留一个项目/工作空间".into());
            }
            let before = guard.workspaces.len();
            guard.workspaces.retain(|w| w.id != trimmed);
            if guard.workspaces.len() == before {
                return Err(format!("未找到工作空间: {}", trimmed));
            }
            if guard.active_workspace_id == trimmed {
                guard.active_workspace_id = guard
                    .workspaces
                    .iter()
                    .find(|w| w.target.is_local())
                    .or_else(|| guard.workspaces.first())
                    .map(|w| w.id.clone())
                    .unwrap_or_default();
            }
            save_registry(self.registry_path.as_path(), &guard)?;
        }
        Ok(self.list_response(true))
    }

    /// Migration helper: ensures an SSH workspace matching the target exists and returns its id.
    pub fn ensure_ssh_workspace(
        &self,
        fallback_name: &str,
        host: &str,
        user: &str,
        port: Option<u16>,
        identity_file: &str,
        remote_cwd: &str,
    ) -> Option<String> {
        let target = WorkspaceTarget::Ssh {
            host: host.trim().to_string(),
            user: user.trim().to_string(),
            port,
            identity_file: identity_file.trim().to_string(),
            remote_cwd: remote_cwd.trim().to_string(),
        };
        let normalized = normalize_target(target).ok()?;
        let key = target_identity_key(&normalized);
        let mut guard = self.registry.lock().ok()?;
        if let Some(existing) = guard
            .workspaces
            .iter()
            .find(|w| target_identity_key(&w.target) == key)
        {
            return Some(existing.id.clone());
        }
        let now = now_ms();
        let name = if !fallback_name.trim().is_empty() {
            fallback_name.trim().to_string()
        } else {
            derive_workspace_name(&normalized, self.config_dir.as_path())
        };
        let entry = WorkspaceEntry {
            id: generate_workspace_id(&guard.workspaces, now),
            name,
            color: pick_next_color(&guard.workspaces),
            pinned: false,
            target: normalized,
            created_at_ms: now,
            last_used_at_ms: now,
        };
        let id = entry.id.clone();
        guard.workspaces.push(entry);
        let _ = save_registry(self.registry_path.as_path(), &guard);
        Some(id)
    }

    /// Migration helper: ensures a Codex Cloud workspace matching `env_id` exists and returns its id.
    pub fn ensure_cloud_workspace(
        &self,
        fallback_name: &str,
        env_id: &str,
        label: &str,
    ) -> Option<String> {
        let target = WorkspaceTarget::CodexCloud {
            env_id: env_id.trim().to_string(),
            label: label.trim().to_string(),
        };
        let normalized = normalize_target(target).ok()?;
        let key = target_identity_key(&normalized);
        let mut guard = self.registry.lock().ok()?;
        if let Some(existing) = guard
            .workspaces
            .iter()
            .find(|w| target_identity_key(&w.target) == key)
        {
            return Some(existing.id.clone());
        }
        let now = now_ms();
        let derived = derive_workspace_name(&normalized, self.config_dir.as_path());
        let name = if !label.trim().is_empty() {
            label.trim().to_string()
        } else if !fallback_name.trim().is_empty() {
            fallback_name.trim().to_string()
        } else {
            derived
        };
        let entry = WorkspaceEntry {
            id: generate_workspace_id(&guard.workspaces, now),
            name,
            color: pick_next_color(&guard.workspaces),
            pinned: false,
            target: normalized,
            created_at_ms: now,
            last_used_at_ms: now,
        };
        let id = entry.id.clone();
        guard.workspaces.push(entry);
        let _ = save_registry(self.registry_path.as_path(), &guard);
        Some(id)
    }

    /// Backwards-compatible update for the active local workspace (used by SettingsModal).
    pub fn update_config(&self, next: WorkspaceConfig) -> Result<WorkspaceSnapshot, String> {
        let target_id = self.default_local_workspace_id();
        let normalized_root = normalize_opt_path(next.project_root).unwrap_or_default();
        let ue_override = normalize_opt_path(next.ue_root_override);
        let cfg_path = normalize_opt_path(next.project_config_path);

        let updated_entry = {
            let mut guard = self
                .registry
                .lock()
                .map_err(|_| "Workspace 配置锁异常".to_string())?;
            let Some(entry) = guard.workspaces.iter_mut().find(|w| w.id == target_id) else {
                return Err("未找到本地工作空间".into());
            };
            let next_target = WorkspaceTarget::Local {
                root_path: normalized_root,
                ue_root_override: ue_override,
                project_config_path: cfg_path,
            };
            entry.name = derive_workspace_name(&next_target, self.config_dir.as_path());
            entry.target = next_target;
            entry.last_used_at_ms = now_ms();
            let cloned = entry.clone();
            save_registry(self.registry_path.as_path(), &guard)?;
            cloned
        };

        Ok(self.snapshot_entry(&updated_entry, true))
    }

    pub fn snapshot_light(&self) -> WorkspaceSnapshot {
        self.snapshot_light_for(None)
    }

    pub fn snapshot_for(&self, workspace_id: Option<&str>) -> WorkspaceSnapshot {
        let entry = self.resolve_workspace(workspace_id);
        self.snapshot_entry(&entry, true)
    }

    pub fn snapshot_light_for(&self, workspace_id: Option<&str>) -> WorkspaceSnapshot {
        let entry = self.resolve_workspace(workspace_id);
        self.snapshot_entry(&entry, false)
    }

    pub fn project_root_for(&self, workspace_id: Option<&str>) -> PathBuf {
        let entry = self.resolve_workspace(workspace_id);
        match &entry.target {
            WorkspaceTarget::Local { root_path, .. } => PathBuf::from(root_path),
            _ => PathBuf::new(),
        }
    }

    fn snapshot_entry(
        &self,
        entry: &WorkspaceEntry,
        include_svn_conflicts: bool,
    ) -> WorkspaceSnapshot {
        match &entry.target {
            WorkspaceTarget::Local {
                root_path,
                ue_root_override,
                project_config_path,
            } => {
                let cfg = WorkspaceConfig {
                    project_root: if root_path.trim().is_empty() {
                        None
                    } else {
                        Some(root_path.clone())
                    },
                    ue_root_override: ue_root_override.clone(),
                    project_config_path: project_config_path.clone(),
                };
                let (bootstrap_cfg, _) = load_project_config(
                    cfg.project_config_path.as_deref(),
                    cfg.project_root.as_deref().map(Path::new),
                    self.config_dir.as_path(),
                );
                let project_root = resolve_project_root(&cfg, &bootstrap_cfg);
                let project_path = Path::new(&project_root);

                let (mut project_config, project_config_source) = load_project_config(
                    cfg.project_config_path.as_deref(),
                    Some(project_path),
                    self.config_dir.as_path(),
                );
                if project_config.project_name.trim().is_empty() {
                    project_config.project_name = if !entry.name.trim().is_empty() {
                        entry.name.clone()
                    } else {
                        project_path
                            .file_name()
                            .and_then(|s| s.to_str())
                            .map(|s| s.to_string())
                            .unwrap_or_else(|| "Workspace".into())
                    };
                }

                let uproject_name =
                    discover_uproject_filename(project_path, &project_config.engine);
                let engine_association = uproject_name
                    .as_deref()
                    .and_then(|name| read_engine_association(project_path, name));
                let (ue_root, ue_auto_detected) = resolve_ue_root(
                    &cfg,
                    &project_config,
                    &project_root,
                    engine_association.as_deref(),
                );

                let ue_path = Path::new(&ue_root);
                let ts_dir = project_path.join(&project_config.engine.typescript_dir);

                let health = WorkspaceHealth {
                    has_uproject: uproject_name.is_some(),
                    has_unreal_editor: !ue_root.is_empty()
                        && ue_path
                            .join("Engine")
                            .join("Binaries")
                            .join("Win64")
                            .join("UnrealEditor.exe")
                            .is_file(),
                    has_ubt: !ue_root.is_empty()
                        && ue_path
                            .join("Engine")
                            .join("Binaries")
                            .join("DotNET")
                            .join("UnrealBuildTool")
                            .join("UnrealBuildTool.exe")
                            .is_file(),
                    has_ts_package: ts_dir.join("package.json").is_file()
                        || project_path.join("package.json").is_file(),
                    has_git: project_path.join(".git").exists(),
                    has_svn: project_path.join(".svn").exists(),
                    editor_running: if uproject_name.is_some()
                        || project_config.engine.enabled == Some(true)
                    {
                        is_editor_running()
                    } else {
                        false
                    },
                };

                let git = if health.has_git {
                    inspect_git(&project_root)
                } else {
                    GitStatusInfo::default()
                };

                let svn = if health.has_svn {
                    inspect_svn(&project_root, include_svn_conflicts)
                } else {
                    SvnStatusInfo::default()
                };

                WorkspaceSnapshot {
                    workspace_id: entry.id.clone(),
                    workspace_name: entry.name.clone(),
                    workspace_color: entry.color.clone(),
                    workspace_target: entry.target.clone(),
                    project_root,
                    ue_root,
                    ue_auto_detected,
                    engine_association,
                    uproject_name,
                    project_config,
                    project_config_source,
                    health,
                    git,
                    svn,
                }
            }
            WorkspaceTarget::Ssh { .. } | WorkspaceTarget::CodexCloud { .. } => {
                let (mut project_config, project_config_source) =
                    load_project_config(None, None, self.config_dir.as_path());
                project_config.project_name = entry.name.clone();
                if project_config.issue_prefix == "TASK" {
                    let derived_prefix = derive_issue_prefix_from_name(&entry.name);
                    if !derived_prefix.is_empty() {
                        project_config.issue_prefix = derived_prefix;
                    }
                }
                WorkspaceSnapshot {
                    workspace_id: entry.id.clone(),
                    workspace_name: entry.name.clone(),
                    workspace_color: entry.color.clone(),
                    workspace_target: entry.target.clone(),
                    project_root: String::new(),
                    ue_root: String::new(),
                    ue_auto_detected: true,
                    engine_association: None,
                    uproject_name: None,
                    project_config,
                    project_config_source,
                    health: WorkspaceHealth::default(),
                    git: GitStatusInfo::default(),
                    svn: SvnStatusInfo::default(),
                }
            }
        }
    }
}

fn load_registry(path: &Path) -> Option<WorkspaceRegistryState> {
    let raw = fs::read_to_string(path).ok()?;
    let parsed: WorkspaceRegistryState = serde_json::from_str(&raw).ok()?;
    if parsed.workspaces.is_empty() {
        return None;
    }
    Some(parsed)
}

fn save_registry(path: &Path, state: &WorkspaceRegistryState) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("无法创建配置目录 {}: {}", parent.display(), e))?;
    }
    let json = serde_json::to_string_pretty(state)
        .map_err(|e| format!("序列化工作空间注册表失败: {}", e))?;
    fs::write(path, json).map_err(|e| format!("写入工作空间注册表失败: {}", e))
}

fn normalize_target(target: WorkspaceTarget) -> Result<WorkspaceTarget, String> {
    match target {
        WorkspaceTarget::Local {
            root_path,
            ue_root_override,
            project_config_path,
        } => {
            let root = root_path
                .trim()
                .trim_end_matches(['\\', '/'])
                .to_string();
            if root.is_empty() {
                return Err("本地项目根目录不能为空".into());
            }
            Ok(WorkspaceTarget::Local {
                root_path: root,
                ue_root_override: normalize_opt_path(ue_root_override),
                project_config_path: normalize_opt_path(project_config_path),
            })
        }
        WorkspaceTarget::Ssh {
            host,
            user,
            port,
            identity_file,
            remote_cwd,
        } => {
            let clean_host = host.trim().to_string();
            if clean_host.is_empty() {
                return Err("SSH 远程主机地址不能为空".into());
            }
            Ok(WorkspaceTarget::Ssh {
                host: clean_host,
                user: user.trim().to_string(),
                port: port.filter(|p| *p > 0),
                identity_file: identity_file.trim().to_string(),
                remote_cwd: remote_cwd.trim().to_string(),
            })
        }
        WorkspaceTarget::CodexCloud { env_id, label } => {
            let raw_env = env_id.trim().to_string();
            let raw_label = label.trim().to_string();
            let resolved_id = if raw_env.is_empty() {
                String::new()
            } else {
                crate::codex_app_server::resolve_codex_cloud_env_id(&raw_env)
            };
            let final_label = if !raw_label.is_empty() {
                raw_label
            } else if !resolved_id.is_empty() {
                crate::codex_app_server::discover_codex_cloud_environments()
                    .into_iter()
                    .find(|e| e.id == resolved_id)
                    .map(|e| e.name)
                    .unwrap_or_else(|| raw_env.clone())
            } else {
                "Default Cloud".into()
            };
            Ok(WorkspaceTarget::CodexCloud {
                env_id: resolved_id,
                label: final_label,
            })
        }
    }
}

fn target_identity_key(target: &WorkspaceTarget) -> String {
    match target {
        WorkspaceTarget::Local { root_path, .. } => format!(
            "local:{}",
            root_path
                .trim()
                .replace('/', "\\")
                .trim_end_matches('\\')
                .to_ascii_lowercase()
        ),
        WorkspaceTarget::Ssh {
            host,
            user,
            port,
            remote_cwd,
            ..
        } => format!(
            "ssh:{}@{}:{}:{}",
            user.trim().to_ascii_lowercase(),
            host.trim().to_ascii_lowercase(),
            port.unwrap_or(22),
            remote_cwd.trim().trim_end_matches('/')
        ),
        WorkspaceTarget::CodexCloud { env_id, .. } => {
            let id = env_id.trim();
            if id.is_empty() || id == "asenvcfg_base" {
                "cloud:default".into()
            } else {
                format!("cloud:{}", id.to_ascii_lowercase())
            }
        }
    }
}

fn derive_workspace_name(target: &WorkspaceTarget, config_dir: &Path) -> String {
    match target {
        WorkspaceTarget::Local {
            root_path,
            project_config_path,
            ..
        } => {
            let p = Path::new(root_path);
            let (cfg, _) = load_project_config(
                project_config_path.as_deref(),
                if root_path.is_empty() { None } else { Some(p) },
                config_dir,
            );
            if !cfg.project_name.trim().is_empty() {
                return cfg.project_name.trim().to_string();
            }
            p.file_name()
                .and_then(|s| s.to_str())
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .unwrap_or_else(|| "本地项目".into())
        }
        WorkspaceTarget::Ssh {
            host, remote_cwd, ..
        } => {
            let dir_name = remote_cwd
                .trim()
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .filter(|s| !s.is_empty() && *s != "~");
            match dir_name {
                Some(name) => format!("{} ({})", name, host),
                None => host.clone(),
            }
        }
        WorkspaceTarget::CodexCloud { env_id, label } => {
            if !label.trim().is_empty() {
                return label.trim().to_string();
            }
            if !env_id.trim().is_empty() {
                if let Some(found) = crate::codex_app_server::discover_codex_cloud_environments()
                    .into_iter()
                    .find(|e| e.id == env_id.trim())
                {
                    return found.name;
                }
                return env_id.trim().to_string();
            }
            "Codex Cloud".into()
        }
    }
}

fn derive_issue_prefix_from_name(name: &str) -> String {
    let ascii: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .take(5)
        .collect::<String>()
        .to_ascii_uppercase();
    if ascii.len() >= 2 {
        ascii
    } else {
        "TASK".into()
    }
}

fn pick_next_color(existing: &[WorkspaceEntry]) -> String {
    for &c in WORKSPACE_COLORS {
        if !existing.iter().any(|w| w.color == c) {
            return c.into();
        }
    }
    WORKSPACE_COLORS[existing.len() % WORKSPACE_COLORS.len()].into()
}

fn generate_workspace_id(existing: &[WorkspaceEntry], now: u64) -> String {
    let mut seq = existing.len() + 1;
    loop {
        let candidate = format!("ws-{}-{}", seq, now % 100_000);
        if !existing.iter().any(|w| w.id == candidate) {
            return candidate;
        }
        seq += 1;
    }
}

fn load_config(path: &Path) -> Option<WorkspaceConfig> {
    let raw = fs::read_to_string(path).ok()?;
    serde_json::from_str(&raw).ok()
}

fn normalize_opt_path(input: Option<String>) -> Option<String> {
    input
        .map(|s| s.trim().trim_end_matches(['\\', '/']).to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_project_root(cfg: &WorkspaceConfig, project_cfg: &ProjectConfig) -> String {
    if let Some(custom) = &cfg.project_root {
        return custom.clone();
    }

    for candidate in &project_cfg.default_project_candidates {
        let trimmed = candidate.trim();
        if !trimmed.is_empty() && Path::new(trimmed).is_dir() {
            return trimmed.to_string();
        }
    }

    if let Ok(cwd) = std::env::current_dir() {
        return cwd.to_string_lossy().to_string();
    }

    String::new()
}

fn read_engine_association(project_root: &Path, uproject_name: &str) -> Option<String> {
    let uproject = project_root.join(uproject_name);
    let raw = fs::read_to_string(uproject).ok()?;
    let val: serde_json::Value = serde_json::from_str(&raw).ok()?;
    val.get("EngineAssociation")
        .and_then(|v| v.as_str())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn resolve_ue_root(
    cfg: &WorkspaceConfig,
    project_cfg: &ProjectConfig,
    project_root: &str,
    engine_assoc: Option<&str>,
) -> (String, bool) {
    if let Some(override_root) = &cfg.ue_root_override {
        return (override_root.clone(), false);
    }

    if let Some(assoc) = engine_assoc {
        if let Some(from_reg) = query_ue_registry_build(assoc) {
            return (from_reg, true);
        }
    }

    let mut candidates: Vec<PathBuf> = project_cfg
        .engine
        .engine_candidates
        .iter()
        .map(|s| PathBuf::from(s.trim()))
        .filter(|p| !p.as_os_str().is_empty())
        .collect();

    if let Some(parent) = Path::new(project_root).parent() {
        candidates.push(parent.join("UnrealEngine"));
    }

    for candidate in candidates {
        if candidate
            .join("Engine")
            .join("Binaries")
            .join("Win64")
            .join("UnrealEditor.exe")
            .is_file()
        {
            return (candidate.to_string_lossy().to_string(), true);
        }
    }

    (String::new(), true)
}

fn query_ue_registry_build(engine_assoc: &str) -> Option<String> {
    #[cfg(target_os = "windows")]
    {
        let output = silent_command("reg")
            .args([
                "query",
                r"HKCU\Software\Epic Games\Unreal Engine\Builds",
                "/v",
                engine_assoc,
            ])
            .output()
            .ok()?;
        if !output.status.success() {
            return None;
        }
        let text = decode_lossy(&output.stdout);
        for line in text.lines() {
            if let Some(idx) = line.find("REG_SZ") {
                let value = line[idx + "REG_SZ".len()..]
                    .trim()
                    .replace('/', "\\")
                    .trim_end_matches('\\')
                    .to_string();
                if !value.is_empty() && Path::new(&value).exists() {
                    return Some(value);
                }
            }
        }
        None
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = engine_assoc;
        None
    }
}

fn inspect_git(project_root: &str) -> GitStatusInfo {
    let mut info = GitStatusInfo::default();

    let status_out = silent_command("git")
        .args(["-C", project_root, "status", "--porcelain=v1", "-b"])
        .output();

    if let Ok(out) = status_out {
        if out.status.success() {
            info.available = true;
            let text = decode_lossy(&out.stdout);
            let mut lines = text.lines();
            if let Some(header) = lines.next() {
                let trimmed = header.trim_start_matches("## ").trim();
                let branch = trimmed
                    .split("...")
                    .next()
                    .unwrap_or(trimmed)
                    .trim()
                    .to_string();
                info.branch = branch;
            }
            info.dirty_count = lines.filter(|l| !l.trim().is_empty()).count();
        }
    }

    if info.available {
        if let Ok(out) = silent_command("git")
            .args(["-C", project_root, "log", "-1", "--format=%h\x1f%s"])
            .output()
        {
            if out.status.success() {
                let text = decode_lossy(&out.stdout);
                let trimmed = text.trim();
                let mut parts = trimmed.splitn(2, '\x1f');
                info.short_sha = parts.next().unwrap_or("").to_string();
                info.last_subject = parts.next().unwrap_or("").to_string();
            }
        }
    }

    info
}

fn inspect_svn(project_root: &str, include_conflicts: bool) -> SvnStatusInfo {
    let mut info = SvnStatusInfo::default();

    let out = silent_command("svn")
        .env("LC_ALL", "C")
        .args(["info", project_root])
        .output();

    if let Ok(output) = out {
        if output.status.success() {
            info.available = true;
            let text = decode_lossy(&output.stdout);
            for line in text.lines() {
                if let Some(v) = line.strip_prefix("Revision:") {
                    info.revision = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("URL:") {
                    info.url = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("Last Changed Author:") {
                    info.last_author = v.trim().to_string();
                } else if let Some(v) = line.strip_prefix("Last Changed Date:") {
                    let raw = v.trim();
                    let short = raw.split('(').next().unwrap_or(raw).trim();
                    info.last_date = short.to_string();
                }
            }
        }
    }

    if info.available && include_conflicts {
        info.conflicts = scan_svn_conflicts(Path::new(project_root));
    }

    info
}

pub fn scan_svn_conflicts(project_root: &Path) -> Vec<SvnConflictEntry> {
    if !project_root.join(".svn").exists() {
        return Vec::new();
    }
    let Ok(output) = silent_command("svn")
        .current_dir(project_root)
        .env("LC_ALL", "C")
        .args(["status", "--quiet", "--non-interactive"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = decode_lossy(&output.stdout);
    parse_svn_status_conflicts(&text)
}

pub fn parse_svn_status_conflicts(output: &str) -> Vec<SvnConflictEntry> {
    let mut conflicts: Vec<SvnConflictEntry> = Vec::new();
    let mut last_was_conflict = false;

    for raw_line in output.lines() {
        let line = raw_line.trim_end_matches('\r');
        let trimmed_start = line.trim_start();
        if let Some(rest) = trimmed_start.strip_prefix('>') {
            if last_was_conflict {
                let detail = rest.trim();
                if !detail.is_empty() {
                    if let Some(entry) = conflicts.last_mut() {
                        match &mut entry.detail {
                            Some(existing) => {
                                existing.push_str("; ");
                                existing.push_str(detail);
                            }
                            None => entry.detail = Some(detail.to_string()),
                        }
                    }
                }
            }
            continue;
        }

        let bytes = line.as_bytes();
        if bytes.len() < 9 || bytes[7] != b' ' {
            last_was_conflict = false;
            continue;
        }

        // Validate the 7 status columns per Subversion `svn status` format
        let valid_cols = matches!(
            bytes[0],
            b' ' | b'A' | b'D' | b'M' | b'R' | b'C' | b'X' | b'I' | b'?' | b'!' | b'~'
        ) && matches!(bytes[1], b' ' | b'M' | b'C')
            && matches!(bytes[2], b' ' | b'L')
            && matches!(bytes[3], b' ' | b'+')
            && matches!(bytes[4], b' ' | b'S' | b'X')
            && matches!(bytes[5], b' ' | b'K' | b'O' | b'T' | b'B')
            && matches!(bytes[6], b' ' | b'C');

        if !valid_cols {
            last_was_conflict = false;
            continue;
        }

        let text_conflict = bytes[0] == b'C';
        let prop_conflict = bytes[1] == b'C';
        let tree_conflict = bytes[6] == b'C';

        if !(text_conflict || prop_conflict || tree_conflict) {
            last_was_conflict = false;
            continue;
        }

        let path = line[8..].trim();
        if path.is_empty() {
            last_was_conflict = false;
            continue;
        }

        let count = (text_conflict as u8) + (prop_conflict as u8) + (tree_conflict as u8);
        let kind = if count > 1 {
            "mixed"
        } else if tree_conflict {
            "tree"
        } else if prop_conflict {
            "property"
        } else {
            "text"
        };

        conflicts.push(SvnConflictEntry {
            path: path.to_string(),
            kind: kind.to_string(),
            detail: None,
        });
        last_was_conflict = true;
    }

    conflicts
}

pub fn is_editor_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        if let Ok(output) = silent_command("tasklist")
            .args(["/FI", "IMAGENAME eq UnrealEditor.exe", "/NH"])
            .output()
        {
            if output.status.success() {
                let text = decode_lossy(&output.stdout);
                return text.to_ascii_lowercase().contains("unrealeditor.exe");
            }
        }
        false
    }

    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

pub fn silent_command(program: &str) -> Command {
    let mut cmd = Command::new(program);
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd
}

pub fn decode_lossy(bytes: &[u8]) -> String {
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let (decoded, _, _) = encoding_rs::GB18030.decode(bytes);
    decoded.into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_svn_status_conflicts_accurately() {
        let sample = "\
M       Config\\DefaultEditor.ini
     K  Config\\IOS\\IOSScalability.ini
C       Content\\VFX\\FX_Test.uasset
 C      Content\\Props\\Prop_A.uasset
      C Content\\DeletedDir\\OldAsset.uasset
      >   local file edit, incoming file delete upon update
M     C Content\\中文目录\\Model.uasset
      >   local edit, incoming move upon update
CC      Content\\BothConflict.ini
!M      Content\\MissingModified.uasset
Checking some informational line that starts with C
";
        let conflicts = parse_svn_status_conflicts(sample);
        assert_eq!(conflicts.len(), 5);

        assert_eq!(conflicts[0].path, r"Content\VFX\FX_Test.uasset");
        assert_eq!(conflicts[0].kind, "text");
        assert_eq!(conflicts[0].detail, None);

        assert_eq!(conflicts[1].path, r"Content\Props\Prop_A.uasset");
        assert_eq!(conflicts[1].kind, "property");

        assert_eq!(conflicts[2].path, r"Content\DeletedDir\OldAsset.uasset");
        assert_eq!(conflicts[2].kind, "tree");
        assert_eq!(
            conflicts[2].detail.as_deref(),
            Some("local file edit, incoming file delete upon update")
        );

        assert_eq!(conflicts[3].path, r"Content\中文目录\Model.uasset");
        assert_eq!(conflicts[3].kind, "tree");
        assert_eq!(
            conflicts[3].detail.as_deref(),
            Some("local edit, incoming move upon update")
        );

        assert_eq!(conflicts[4].path, r"Content\BothConflict.ini");
        assert_eq!(conflicts[4].kind, "mixed");
    }

    #[test]
    fn workspace_manager_saves_deduplicates_migrates_and_deletes() {
        let dir = std::env::temp_dir().join(format!(
            "megacook-ws-test-{}-{}",
            std::process::id(),
            now_ms()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");

        // Write legacy workspace.json to verify one-time migration
        let legacy_root = dir.join("ProjectAlpha");
        std::fs::create_dir_all(&legacy_root).expect("mkdir alpha");
        let legacy_cfg = WorkspaceConfig {
            project_root: Some(legacy_root.to_string_lossy().to_string()),
            ue_root_override: None,
            project_config_path: None,
        };
        std::fs::write(
            dir.join("workspace.json"),
            serde_json::to_string(&legacy_cfg).unwrap(),
        )
        .expect("write legacy");

        let mgr = WorkspaceManager::new(dir.clone());
        let initial = mgr.list_response(false);
        assert_eq!(initial.workspaces.len(), 1);
        assert_eq!(initial.workspaces[0].name, "ProjectAlpha");
        let alpha_id = initial.workspaces[0].id.clone();

        // Add SSH workspace and verify deduplication
        let ssh1 = mgr
            .ensure_ssh_workspace(
                "Linux Server",
                "dev-linux",
                "root",
                Some(22),
                "",
                "/data/repo",
            )
            .expect("ensure ssh1");
        let ssh2 = mgr
            .ensure_ssh_workspace(
                "Ignored Duplicate",
                "dev-linux",
                "root",
                Some(22),
                "",
                "/data/repo",
            )
            .expect("ensure ssh2");
        assert_eq!(ssh1, ssh2);

        // Add Codex Cloud workspace
        let cloud = mgr
            .ensure_cloud_workspace("UE5 Cloud", "env_abc", "UE5 Cloud")
            .expect("ensure cloud");
        assert_eq!(mgr.list_response(false).workspaces.len(), 3);

        // Deleting SSH & Cloud succeeds; deleting the last remaining workspace fails
        mgr.delete_workspace(&ssh1).expect("delete ssh");
        mgr.delete_workspace(&cloud).expect("delete cloud");
        assert_eq!(mgr.list_response(false).workspaces.len(), 1);
        assert!(mgr.delete_workspace(&alpha_id).is_err());

        let _ = std::fs::remove_dir_all(&dir);
    }
}
