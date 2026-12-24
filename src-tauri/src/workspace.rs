use crate::models::{
    GitStatusInfo, SvnConflictEntry, SvnStatusInfo, WorkspaceConfig, WorkspaceHealth,
    WorkspaceSnapshot,
};
use crate::project_config::{
    discover_uproject_filename, load_project_config, ProjectConfig,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

#[derive(Clone)]
pub struct WorkspaceManager {
    config_dir: Arc<PathBuf>,
    config_path: Arc<PathBuf>,
    config: Arc<Mutex<WorkspaceConfig>>,
}

impl WorkspaceManager {
    pub fn new(config_dir: PathBuf) -> Self {
        let config_path = config_dir.join("workspace.json");
        let config = load_config(&config_path).unwrap_or_default();
        Self {
            config_dir: Arc::new(config_dir),
            config_path: Arc::new(config_path),
            config: Arc::new(Mutex::new(config)),
        }
    }

    pub fn update_config(&self, next: WorkspaceConfig) -> Result<WorkspaceSnapshot, String> {
        let normalized = WorkspaceConfig {
            project_root: normalize_opt_path(next.project_root),
            ue_root_override: normalize_opt_path(next.ue_root_override),
            project_config_path: normalize_opt_path(next.project_config_path),
        };

        if let Some(parent) = self.config_path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("无法创建配置目录 {}: {}", parent.display(), e))?;
        }
        let json = serde_json::to_string_pretty(&normalized)
            .map_err(|e| format!("序列化配置失败: {}", e))?;
        fs::write(self.config_path.as_path(), json)
            .map_err(|e| format!("写入配置文件失败: {}", e))?;

        {
            let mut guard = self
                .config
                .lock()
                .map_err(|_| "Workspace 配置锁异常".to_string())?;
            *guard = normalized;
        }

        Ok(self.snapshot())
    }

    pub fn snapshot(&self) -> WorkspaceSnapshot {
        self.snapshot_inner(true)
    }

    pub fn snapshot_light(&self) -> WorkspaceSnapshot {
        self.snapshot_inner(false)
    }

    fn config_and_root(&self) -> (WorkspaceConfig, String) {
        let cfg = self
            .config
            .lock()
            .map(|g| g.clone())
            .unwrap_or_default();

        // First load user-level / explicit config so default_project_candidates can participate
        let (bootstrap_cfg, _) = load_project_config(
            cfg.project_config_path.as_deref(),
            cfg.project_root.as_deref().map(Path::new),
            self.config_dir.as_path(),
        );

        let project_root = resolve_project_root(&cfg, &bootstrap_cfg);
        (cfg, project_root)
    }

    pub fn project_root(&self) -> PathBuf {
        PathBuf::from(self.config_and_root().1)
    }

    fn snapshot_inner(&self, include_svn_conflicts: bool) -> WorkspaceSnapshot {
        let (cfg, project_root) = self.config_and_root();
        let project_path = Path::new(&project_root);

        // Reload with resolved project_root so `<project_root>/.megacook.json` takes effect
        let (mut project_config, project_config_source) = load_project_config(
            cfg.project_config_path.as_deref(),
            Some(project_path),
            self.config_dir.as_path(),
        );
        if project_config.project_name.trim().is_empty() {
            project_config.project_name = project_path
                .file_name()
                .and_then(|s| s.to_str())
                .map(|s| s.to_string())
                .unwrap_or_else(|| "Workspace".into());
        }

        let uproject_name = discover_uproject_filename(project_path, &project_config.engine);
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
}
