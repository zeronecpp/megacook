use crate::models::{
    TaskCatalogResponse, TaskCategory, TaskDefinition, TaskMode, TaskParamDef, WorkspaceSnapshot,
};
use crate::project_config::{derive_project_stem, CustomTaskConfig};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone)]
pub enum StepBehavior {
    Normal,
    CompileScriptIfTsUpdated {
        project_root: PathBuf,
        ts_dir_rel: String,
        type_def_rel: String,
        ts_versions_rel: Option<String>,
        editor_typing_endpoint: Option<String>,
        editor_typing_payload: Option<String>,
    },
    CompileScriptAlways {
        project_root: PathBuf,
        ts_dir_rel: String,
        type_def_rel: String,
        editor_typing_endpoint: Option<String>,
        editor_typing_payload: Option<String>,
    },
    SvnUpdateWithPluginWin64Exclude {
        project_root: PathBuf,
    },
}

#[derive(Debug, Clone)]
pub struct CommandStep {
    pub label: String,
    pub program: String,
    pub args: Vec<String>,
    pub cwd: PathBuf,
    pub env: Vec<(String, String)>,
    pub detached: bool,
    pub behavior: StepBehavior,
}

#[derive(Debug, Clone)]
pub struct ExecutionPlan {
    pub task_id: String,
    pub task_name: String,
    pub mode: TaskMode,
    pub conflict_group: Option<String>,
    pub steps: Vec<CommandStep>,
}

pub fn build_catalog(snapshot: &WorkspaceSnapshot) -> TaskCatalogResponse {
    let mut tasks = builtin_tasks(snapshot);
    let custom_defs: Vec<TaskDefinition> = snapshot
        .project_config
        .custom_tasks
        .iter()
        .map(|ct| custom_task_to_definition(ct, snapshot))
        .collect();
    tasks.extend(custom_defs);

    let discovered_bats = scan_root_bats(snapshot);
    TaskCatalogResponse {
        tasks,
        discovered_bats,
    }
}

fn ubt_path(snapshot: &WorkspaceSnapshot) -> PathBuf {
    Path::new(&snapshot.ue_root)
        .join("Engine")
        .join("Binaries")
        .join("DotNET")
        .join("UnrealBuildTool")
        .join("UnrealBuildTool.exe")
}

fn editor_exe(snapshot: &WorkspaceSnapshot) -> PathBuf {
    Path::new(&snapshot.ue_root)
        .join("Engine")
        .join("Binaries")
        .join("Win64")
        .join("UnrealEditor.exe")
}

fn editor_cmd_exe(snapshot: &WorkspaceSnapshot) -> PathBuf {
    Path::new(&snapshot.ue_root)
        .join("Engine")
        .join("Binaries")
        .join("Win64")
        .join("UnrealEditor-Cmd.exe")
}

fn uproject_file_name(snapshot: &WorkspaceSnapshot) -> String {
    if let Some(name) = &snapshot.uproject_name {
        return name.clone();
    }
    if let Some(explicit) = &snapshot.project_config.engine.uproject_file {
        if !explicit.trim().is_empty() {
            return explicit.trim().to_string();
        }
    }
    let stem = derive_project_stem(None, Path::new(&snapshot.project_root));
    format!("{}.uproject", stem)
}

fn uproject_path(snapshot: &WorkspaceSnapshot) -> PathBuf {
    Path::new(&snapshot.project_root).join(uproject_file_name(snapshot))
}

fn editor_target_name(snapshot: &WorkspaceSnapshot) -> String {
    if let Some(t) = snapshot
        .project_config
        .engine
        .editor_target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return t.to_string();
    }
    let stem = derive_project_stem(
        snapshot.uproject_name.as_deref(),
        Path::new(&snapshot.project_root),
    );
    format!("{}Editor", stem)
}

fn game_target_name(snapshot: &WorkspaceSnapshot) -> String {
    if let Some(t) = snapshot
        .project_config
        .engine
        .game_target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return t.to_string();
    }
    derive_project_stem(
        snapshot.uproject_name.as_deref(),
        Path::new(&snapshot.project_root),
    )
}

fn server_target_name(snapshot: &WorkspaceSnapshot) -> String {
    if let Some(t) = snapshot
        .project_config
        .engine
        .server_target
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return t.to_string();
    }
    let stem = derive_project_stem(
        snapshot.uproject_name.as_deref(),
        Path::new(&snapshot.project_root),
    );
    format!("{}Server", stem)
}

fn ts_dir(snapshot: &WorkspaceSnapshot) -> PathBuf {
    let root = Path::new(&snapshot.project_root);
    let configured = root.join(&snapshot.project_config.engine.typescript_dir);
    if configured.join("package.json").is_file() {
        configured
    } else if root.join("package.json").is_file() {
        root.to_path_buf()
    } else {
        configured
    }
}

fn is_engine_project(snapshot: &WorkspaceSnapshot) -> bool {
    match snapshot.project_config.engine.enabled {
        Some(flag) => flag,
        None => snapshot.health.has_uproject,
    }
}

fn param_bool(params: &HashMap<String, String>, key: &str, default_val: bool) -> bool {
    match params.get(key).map(|v| v.trim().to_ascii_lowercase()) {
        Some(v) if v == "true" || v == "1" || v == "yes" => true,
        Some(v) if v == "false" || v == "0" || v == "no" => false,
        _ => default_val,
    }
}

fn param_text(params: &HashMap<String, String>, key: &str) -> String {
    params
        .get(key)
        .map(|v| v.trim().to_string())
        .unwrap_or_default()
}

fn split_extra_args(raw: &str) -> Vec<String> {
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

fn expand_template(
    raw: &str,
    snapshot: &WorkspaceSnapshot,
    params: &HashMap<String, String>,
) -> String {
    let uproj = uproject_path(snapshot).to_string_lossy().to_string();
    let editor = editor_exe(snapshot).to_string_lossy().to_string();
    let editor_cmd = editor_cmd_exe(snapshot).to_string_lossy().to_string();
    let ubt = ubt_path(snapshot).to_string_lossy().to_string();
    let ts_root = ts_dir(snapshot).to_string_lossy().to_string();

    let mut out = raw
        .replace("${projectRoot}", &snapshot.project_root)
        .replace("${ueRoot}", &snapshot.ue_root)
        .replace("${uproject}", &uproj)
        .replace("${editorExe}", &editor)
        .replace("${editorCmdExe}", &editor_cmd)
        .replace("${ubtExe}", &ubt)
        .replace("${tsDir}", &ts_root)
        .replace("${editorTarget}", &editor_target_name(snapshot))
        .replace("${gameTarget}", &game_target_name(snapshot))
        .replace("${serverTarget}", &server_target_name(snapshot));

    for (k, v) in params {
        out = out.replace(&format!("${{param.{}}}", k), v.trim());
    }
    out
}

fn custom_task_to_definition(ct: &CustomTaskConfig, snapshot: &WorkspaceSnapshot) -> TaskDefinition {
    let default_params: HashMap<String, String> = ct
        .params
        .iter()
        .map(|p| (p.key.clone(), p.default_value.clone()))
        .collect();
    let command_preview = ct
        .command_preview
        .as_deref()
        .map(|p| expand_template(p, snapshot, &default_params))
        .unwrap_or_else(|| {
            ct.steps
                .first()
                .map(|s| {
                    let prog = expand_template(&s.program, snapshot, &default_params);
                    let args: Vec<String> = s
                        .args
                        .iter()
                        .map(|a| expand_template(a, snapshot, &default_params))
                        .collect();
                    if args.is_empty() {
                        prog
                    } else {
                        format!("{} {}", prog, args.join(" "))
                    }
                })
                .unwrap_or_default()
        });
    let step_labels = if ct.steps.is_empty() {
        vec![ct.name.clone()]
    } else {
        ct.steps.iter().map(|s| s.label.clone()).collect()
    };

    TaskDefinition {
        id: ct.id.clone(),
        name: ct.name.clone(),
        description: ct.description.clone(),
        category: ct.category.clone(),
        mode: ct.mode.clone(),
        source_bat: ct.source_bat.clone(),
        command_preview,
        conflict_group: ct.conflict_group.clone(),
        requires_ue: ct.requires_ue,
        params: ct.params.clone(),
        step_labels,
    }
}

fn builtin_tasks(snapshot: &WorkspaceSnapshot) -> Vec<TaskDefinition> {
    let proj_name = if snapshot.project_config.project_name.trim().is_empty() {
        "项目"
    } else {
        snapshot.project_config.project_name.trim()
    };
    let uproj_name = uproject_file_name(snapshot);
    let uproj = uproject_path(snapshot).to_string_lossy().to_string();
    let editor = editor_exe(snapshot).to_string_lossy().to_string();
    let ubt = ubt_path(snapshot).to_string_lossy().to_string();
    let ed_target = editor_target_name(snapshot);
    let has_engine = is_engine_project(snapshot);
    let auto_exclude = snapshot.project_config.vcs.svn_auto_exclude_plugin_win64;

    let mut tasks = vec![
        // ================= CORE (高频日常) =================
        TaskDefinition {
            id: "sync-all".into(),
            name: if snapshot.health.has_svn {
                "拉取 Git + SVN".into()
            } else {
                "拉取 Git".into()
            },
            description: if snapshot.health.has_svn {
                "依次执行 git pull --autostash（自动暂存并恢复本地改动）与 svn update".into()
            } else {
                format!("在 {} 根目录执行 git pull --autostash", proj_name)
            },
            category: TaskCategory::Core,
            mode: TaskMode::Foreground,
            source_bat: None,
            command_preview: if snapshot.health.has_svn {
                "git pull --autostash --no-edit && svn update --non-interactive".into()
            } else {
                "git pull --autostash --no-edit".into()
            },
            conflict_group: Some("vcs".into()),
            requires_ue: false,
            params: vec![],
            step_labels: if snapshot.health.has_svn {
                vec!["拉取 Git (autostash)".into(), "拉取 SVN".into()]
            } else {
                vec!["拉取 Git (autostash)".into()]
            },
        },
        TaskDefinition {
            id: "git-pull".into(),
            name: "拉取 Git".into(),
            description: format!(
                "在 {} 根目录执行 git pull --autostash（自动暂存改动、拉取后自动恢复）",
                proj_name
            ),
            category: TaskCategory::Core,
            mode: TaskMode::Foreground,
            source_bat: None,
            command_preview: "git pull --autostash --no-edit".into(),
            conflict_group: Some("vcs".into()),
            requires_ue: false,
            params: vec![TaskParamDef {
                key: "rebase".into(),
                label: "使用 --rebase".into(),
                placeholder: "".into(),
                default_value: "false".into(),
                kind: "boolean".into(),
            }],
            step_labels: vec!["拉取 Git (autostash)".into()],
        },
    ];

    if snapshot.health.has_svn {
        tasks.push(TaskDefinition {
            id: "svn-update".into(),
            name: "拉取 SVN".into(),
            description: if auto_exclude {
                format!(
                    "在 {} 根目录执行 svn update（若拉取到 Plugins/**/Binaries/Win64 二进制，自动使用 theirs 并 exclude）",
                    proj_name
                )
            } else {
                format!("在 {} 根目录执行 svn update --non-interactive", proj_name)
            },
            category: TaskCategory::Core,
            mode: TaskMode::Foreground,
            source_bat: None,
            command_preview: "svn update --non-interactive".into(),
            conflict_group: Some("vcs".into()),
            requires_ue: false,
            params: vec![],
            step_labels: vec!["拉取 SVN".into()],
        });
        tasks.push(TaskDefinition {
            id: "svn-cleanup".into(),
            name: "SVN Cleanup 修复锁".into(),
            description: format!(
                "在 {} 根目录执行 svn cleanup，解决异常中断导致的工作副本锁定",
                proj_name
            ),
            category: TaskCategory::Maintenance,
            mode: TaskMode::Foreground,
            source_bat: None,
            command_preview: "svn cleanup".into(),
            conflict_group: Some("vcs".into()),
            requires_ue: false,
            params: vec![],
            step_labels: vec!["执行 SVN Cleanup".into()],
        });
    }

    if snapshot.health.has_ts_package {
        let ts_label = snapshot.project_config.engine.typescript_dir.clone();
        tasks.extend([
            TaskDefinition {
                id: "build-ts".into(),
                name: "编译 TypeScript".into(),
                description: if has_engine {
                    "TS 源码有更新时自动生成引擎类型定义，再执行 npm run build".into()
                } else {
                    "执行 npm run build 编译 TypeScript".into()
                },
                category: TaskCategory::Core,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: if has_engine {
                    "[TS更新时] 生成类型 → npm.cmd run build".into()
                } else {
                    format!("npm.cmd run build (in {}/)", ts_label)
                },
                conflict_group: Some("ts-build".into()),
                requires_ue: false,
                params: vec![],
                step_labels: if has_engine {
                    vec![
                        "生成 TS 类型 (按需)".into(),
                        "编译 TypeScript".into(),
                    ]
                } else {
                    vec!["编译 TypeScript".into()]
                },
            },
            TaskDefinition {
                id: "ts-watch".into(),
                name: "TypeScript Watch 监听编译".into(),
                description: "运行 npm run dev 增量监听编译（可随时点击停止）".into(),
                category: TaskCategory::Script,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!("npm.cmd run dev (in {}/)", ts_label),
                conflict_group: Some("ts-build".into()),
                requires_ue: false,
                params: vec![],
                step_labels: vec!["TypeScript Watch 监听中".into()],
            },
            TaskDefinition {
                id: "ts-clean-build".into(),
                name: "清理并全量重编 TS".into(),
                description: "执行 tsc --clean 清理旧产物后再完整执行 npm run build".into(),
                category: TaskCategory::Script,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: "npx.cmd tsc --build ./tsconfig.json --clean && npm.cmd run build"
                    .into(),
                conflict_group: Some("ts-build".into()),
                requires_ue: false,
                params: vec![],
                step_labels: vec!["清理 TS 缓存".into(), "全量编译 TypeScript".into()],
            },
            TaskDefinition {
                id: "ts-npm-ci".into(),
                name: "同步 TypeScript 依赖 (npm ci)".into(),
                description: "执行 npm ci 确保 node_modules 与 lockfile 一致".into(),
                category: TaskCategory::Script,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!("npm.cmd ci (in {}/)", ts_label),
                conflict_group: Some("ts-build".into()),
                requires_ue: false,
                params: vec![],
                step_labels: vec!["执行 npm ci".into()],
            },
        ]);
    }

    if has_engine {
        tasks.extend([
            TaskDefinition {
                id: "build-editor".into(),
                name: "编译 Editor".into(),
                description: format!(
                    "调用 UnrealBuildTool 编译 {} (Win64 Development) 及 ShaderCompileWorker",
                    ed_target
                ),
                category: TaskCategory::Core,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!(
                    "\"{}\" -Target=\"{} Win64 Development\" -Project=\"{}\" -Target=\"ShaderCompileWorker Win64 Development -Quiet\" -WaitMutex -FromMsBuild -log",
                    ubt, ed_target, uproj
                ),
                conflict_group: Some("ue-build".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec![format!("编译 {} & ShaderCompileWorker", ed_target)],
            },
            TaskDefinition {
                id: "launch-editor".into(),
                name: "启动 Editor".into(),
                description: format!(
                    "启动 UnrealEditor 打开 {}，可选先编译 Editor 再启动",
                    uproj_name
                ),
                category: TaskCategory::Core,
                mode: TaskMode::Detached,
                source_bat: None,
                command_preview: format!("\"{}\" \"{}\"", editor, uproj),
                conflict_group: None,
                requires_ue: true,
                params: vec![
                    TaskParamDef {
                        key: "compile".into(),
                        label: "启动前先编译 Editor (UBT)".into(),
                        placeholder: "".into(),
                        default_value: "false".into(),
                        kind: "boolean".into(),
                    },
                    TaskParamDef {
                        key: "extraArgs".into(),
                        label: "附加启动参数".into(),
                        placeholder: "例如 -windowed -ResX=1600 -ResY=900".into(),
                        default_value: "".into(),
                        kind: "text".into(),
                    },
                ],
                step_labels: vec!["启动 UnrealEditor".into()],
            },
            TaskDefinition {
                id: "pipeline-full".into(),
                name: "一键开工（同步 → 编译 Editor → 编译脚本 → 启动）".into(),
                description: "同步代码，编译 Editor，按需编译脚本并启动编辑器".into(),
                category: TaskCategory::Pipeline,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!(
                    "sync → UBT {} → build scripts → UnrealEditor.exe",
                    ed_target
                ),
                conflict_group: Some("pipeline".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec![
                    "同步代码".into(),
                    format!("编译 {}", ed_target),
                    "编译脚本".into(),
                    "启动 UnrealEditor".into(),
                ],
            },
            TaskDefinition {
                id: "launch-editor-client".into(),
                name: "启动 Editor Client (-game)".into(),
                description: "独立客户端模式启动 UnrealEditor".into(),
                category: TaskCategory::Launch,
                mode: TaskMode::Detached,
                source_bat: None,
                command_preview: format!("\"{}\" \"{}\" -game -skipcompile", editor, uproj),
                conflict_group: None,
                requires_ue: true,
                params: vec![TaskParamDef {
                    key: "extraArgs".into(),
                    label: "附加启动参数".into(),
                    placeholder: "例如 -windowed -ResX=1600 -ResY=900".into(),
                    default_value: "".into(),
                    kind: "text".into(),
                }],
                step_labels: vec!["启动 Editor Client".into()],
            },
            TaskDefinition {
                id: "compile-script".into(),
                name: "生成脚本类型 (CompileScript)".into(),
                description: "触发引擎脚本类型定义生成（UnrealEditor-Cmd -run=CompileScript）".into(),
                category: TaskCategory::Script,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: "UnrealEditor-Cmd -run=CompileScript".into(),
                conflict_group: Some("ts-build".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec!["生成脚本类型 (CompileScript)".into()],
            },
            TaskDefinition {
                id: "cook-client".into(),
                name: "Cook Client (WindowsClient)".into(),
                description: "编译 Editor 后 Cook WindowsClient 资源".into(),
                category: TaskCategory::Build,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!(
                    "UBT {} → UnrealEditor -run=Cook -TargetPlatform=WindowsClient",
                    ed_target
                ),
                conflict_group: Some("ue-build".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec![format!("编译 {}", ed_target), "Cook WindowsClient".into()],
            },
            TaskDefinition {
                id: "cook-server".into(),
                name: "Cook Server (WindowsServer)".into(),
                description: "Cook WindowsServer 服务端资源".into(),
                category: TaskCategory::Build,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: "UnrealEditor -run=Cook -TargetPlatform=WindowsServer".into(),
                conflict_group: Some("ue-build".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec!["Cook WindowsServer".into()],
            },
            TaskDefinition {
                id: "git-pull-ue".into(),
                name: "拉取 UnrealEngine Git".into(),
                description: "在已关联的 UnrealEngine 目录执行 git pull --autostash".into(),
                category: TaskCategory::Maintenance,
                mode: TaskMode::Foreground,
                source_bat: None,
                command_preview: format!(
                    "git -C \"{}\" pull --autostash --no-edit",
                    snapshot.ue_root
                ),
                conflict_group: Some("vcs-ue".into()),
                requires_ue: true,
                params: vec![],
                step_labels: vec!["拉取 UnrealEngine Git (autostash)".into()],
            },
        ]);
    }

    tasks
}

fn scan_root_bats(snapshot: &WorkspaceSnapshot) -> Vec<TaskDefinition> {
    let root = Path::new(&snapshot.project_root);
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };

    let mut files: Vec<String> = entries
        .filter_map(|e| e.ok())
        .filter_map(|e| {
            let path = e.path();
            if path.is_file() {
                let ext = path.extension()?.to_str()?;
                if ext.eq_ignore_ascii_case("bat") {
                    return path.file_name()?.to_str().map(|s| s.to_string());
                }
            }
            None
        })
        .collect();

    files.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()));

    files
        .into_iter()
        .map(|filename| {
            let full = root.join(&filename);
            let preview = fs::read_to_string(&full)
                .ok()
                .and_then(|content| {
                    content
                        .lines()
                        .map(|l| l.trim())
                        .find(|l| {
                            !l.is_empty()
                                && !l.starts_with("@echo")
                                && !l.to_ascii_lowercase().starts_with("rem ")
                                && !l.to_ascii_lowercase().starts_with("setlocal")
                        })
                        .map(|l| l.to_string())
                })
                .unwrap_or_else(|| filename.clone());

            TaskDefinition {
                id: format!("bat:{}", filename),
                name: filename.clone(),
                description: format!("直接运行项目根目录脚本 {}", filename),
                category: TaskCategory::BatScript,
                mode: TaskMode::Foreground,
                source_bat: Some(filename.clone()),
                command_preview: preview,
                conflict_group: None,
                requires_ue: false,
                params: vec![TaskParamDef {
                    key: "extraArgs".into(),
                    label: "附加脚本参数".into(),
                    placeholder: "可选命令行参数".into(),
                    default_value: "".into(),
                    kind: "text".into(),
                }],
                step_labels: vec![format!("执行 {}", filename)],
            }
        })
        .collect()
}

pub fn build_execution_plan(
    task_id: &str,
    params: &HashMap<String, String>,
    snapshot: &WorkspaceSnapshot,
) -> Result<ExecutionPlan, String> {
    let proj_dir = PathBuf::from(&snapshot.project_root);
    if !proj_dir.is_dir() {
        return Err(format!("项目根目录不存在: {}", snapshot.project_root));
    }

    let uproj = uproject_path(snapshot).to_string_lossy().to_string();
    let ubt = ubt_path(snapshot).to_string_lossy().to_string();
    let editor = editor_exe(snapshot).to_string_lossy().to_string();
    let editor_cmd = editor_cmd_exe(snapshot).to_string_lossy().to_string();
    let ed_target = editor_target_name(snapshot);
    let ts_root = ts_dir(snapshot);
    let has_engine = is_engine_project(snapshot);

    let require_ue = || -> Result<(), String> {
        if !snapshot.health.has_unreal_editor {
            return Err(format!(
                "未找到 UnrealEditor.exe，请检查设置中的 UE 引擎路径: {}",
                snapshot.ue_root
            ));
        }
        Ok(())
    };

    let require_ubt = || -> Result<(), String> {
        if !snapshot.health.has_ubt {
            return Err(format!(
                "未找到 UnrealBuildTool.exe，请检查设置中的 UE 引擎路径: {}",
                snapshot.ue_root
            ));
        }
        Ok(())
    };

    let require_ts = || -> Result<(), String> {
        if !snapshot.health.has_ts_package {
            return Err(format!("未找到 package.json: {}", ts_root.display()));
        }
        Ok(())
    };

    // Check config-defined custom tasks first so projects can even override/extend catalog entries
    if let Some(ct) = snapshot
        .project_config
        .custom_tasks
        .iter()
        .find(|t| t.id == task_id)
    {
        if ct.requires_ue {
            require_ue()?;
        }
        let mut merged_params: HashMap<String, String> = ct
            .params
            .iter()
            .map(|p| (p.key.clone(), p.default_value.clone()))
            .collect();
        for (k, v) in params {
            merged_params.insert(k.clone(), v.clone());
        }
        let steps: Vec<CommandStep> = ct
            .steps
            .iter()
            .map(|st| {
                let program = expand_template(&st.program, snapshot, &merged_params);
                let mut args: Vec<String> = Vec::new();
                for raw_arg in &st.args {
                    let expanded = expand_template(raw_arg, snapshot, &merged_params);
                    if raw_arg.trim() == "${param.extraArgs}" {
                        args.extend(split_extra_args(&expanded));
                    } else if !expanded.is_empty() {
                        args.push(expanded);
                    }
                }
                let cwd = st
                    .cwd
                    .as_deref()
                    .map(|c| PathBuf::from(expand_template(c, snapshot, &merged_params)))
                    .unwrap_or_else(|| proj_dir.clone());
                let env: Vec<(String, String)> = st
                    .env
                    .iter()
                    .map(|(k, v)| (k.clone(), expand_template(v, snapshot, &merged_params)))
                    .collect();
                CommandStep {
                    label: st.label.clone(),
                    program,
                    args,
                    cwd,
                    env,
                    detached: st.detached || ct.mode == TaskMode::Detached,
                    behavior: StepBehavior::Normal,
                }
            })
            .collect();

        if steps.is_empty() {
            return Err(format!("自定义任务 {} 未配置任何执行步骤", ct.id));
        }

        return Ok(ExecutionPlan {
            task_id: ct.id.clone(),
            task_name: ct.name.clone(),
            mode: ct.mode.clone(),
            conflict_group: ct.conflict_group.clone(),
            steps,
        });
    }

    let step_git_pull = |rebase: bool| -> CommandStep {
        let mut args = vec!["pull".into(), "--autostash".into()];
        if rebase {
            args.push("--rebase".into());
        } else {
            args.push("--no-edit".into());
        }
        CommandStep {
            label: "拉取 Git (autostash)".into(),
            program: "git".into(),
            args,
            cwd: proj_dir.clone(),
            env: vec![("GIT_TERMINAL_PROMPT".into(), "0".into())],
            detached: false,
            behavior: StepBehavior::Normal,
        }
    };

    let step_svn_update = || -> CommandStep {
        let behavior = if snapshot.project_config.vcs.svn_auto_exclude_plugin_win64 {
            StepBehavior::SvnUpdateWithPluginWin64Exclude {
                project_root: proj_dir.clone(),
            }
        } else {
            StepBehavior::Normal
        };
        CommandStep {
            label: "拉取 SVN".into(),
            program: "svn".into(),
            args: vec!["update".into(), "--non-interactive".into()],
            cwd: proj_dir.clone(),
            env: vec![],
            detached: false,
            behavior,
        }
    };

    let step_build_editor = || -> CommandStep {
        CommandStep {
            label: format!("编译 {} & ShaderCompileWorker", ed_target),
            program: ubt.clone(),
            args: vec![
                format!("-Target={} Win64 Development", ed_target),
                format!("-Project={}", uproj),
                "-Target=ShaderCompileWorker Win64 Development -Quiet".into(),
                "-WaitMutex".into(),
                "-FromMsBuild".into(),
                "-log".into(),
            ],
            cwd: proj_dir.clone(),
            env: vec![],
            detached: false,
            behavior: StepBehavior::Normal,
        }
    };

    let step_compile_script = |only_if_ts_updated: bool| -> CommandStep {
        let eng = &snapshot.project_config.engine;
        CommandStep {
            label: if only_if_ts_updated {
                "生成 TS 类型 (CompileScript，按需)".into()
            } else {
                "生成 TS 类型 (CompileScript)".into()
            },
            program: editor_cmd.clone(),
            args: vec![
                uproj.clone(),
                "-run=CompileScript".into(),
                "-LiveCoding=false".into(),
                "-UNATTENDED".into(),
                "-DisablePython".into(),
                "-stdout".into(),
                "-FullStdOutLogOutput".into(),
            ],
            cwd: proj_dir.clone(),
            env: vec![],
            detached: false,
            behavior: if only_if_ts_updated {
                StepBehavior::CompileScriptIfTsUpdated {
                    project_root: proj_dir.clone(),
                    ts_dir_rel: eng.typescript_dir.clone(),
                    type_def_rel: eng.type_def_file.clone(),
                    ts_versions_rel: eng.ts_versions_file.clone(),
                    editor_typing_endpoint: eng.editor_typing_endpoint.clone(),
                    editor_typing_payload: eng.editor_typing_payload.clone(),
                }
            } else {
                StepBehavior::CompileScriptAlways {
                    project_root: proj_dir.clone(),
                    ts_dir_rel: eng.typescript_dir.clone(),
                    type_def_rel: eng.type_def_file.clone(),
                    editor_typing_endpoint: eng.editor_typing_endpoint.clone(),
                    editor_typing_payload: eng.editor_typing_payload.clone(),
                }
            },
        }
    };

    let step_build_ts = || -> CommandStep {
        CommandStep {
            label: "编译 TypeScript".into(),
            program: "npm.cmd".into(),
            args: vec!["run".into(), "build".into()],
            cwd: ts_root.clone(),
            env: vec![],
            detached: false,
            behavior: StepBehavior::Normal,
        }
    };

    let step_launch_editor = |skip_compile: bool, with_log: bool, extra: Vec<String>| -> CommandStep {
        let mut args = vec![uproj.clone()];
        if skip_compile {
            args.push("-skipcompile".into());
        }
        if with_log {
            args.push("-log".into());
        }
        args.extend(extra);
        CommandStep {
            label: "启动 UnrealEditor".into(),
            program: editor.clone(),
            args,
            cwd: proj_dir.clone(),
            env: vec![],
            detached: true,
            behavior: StepBehavior::Normal,
        }
    };

    // Dynamic root .bat runner
    if let Some(bat_name) = task_id.strip_prefix("bat:") {
        if bat_name.contains(['\\', '/', ':']) || bat_name.contains("..") {
            return Err("非法的脚本文件名".into());
        }
        let bat_path = proj_dir.join(bat_name);
        if !bat_path.is_file() {
            return Err(format!("脚本文件不存在: {}", bat_path.display()));
        }
        let mut args = vec![
            "/D".into(),
            "/C".into(),
            bat_path.to_string_lossy().to_string(),
        ];
        args.extend(split_extra_args(&param_text(params, "extraArgs")));
        let mut env = Vec::new();
        if !snapshot.ue_root.is_empty() {
            env.push(("UE_ROOT".into(), snapshot.ue_root.clone()));
            env.push(("UE4_ROOT".into(), snapshot.ue_root.clone()));
        }
        return Ok(ExecutionPlan {
            task_id: task_id.to_string(),
            task_name: bat_name.to_string(),
            mode: TaskMode::Foreground,
            conflict_group: None,
            steps: vec![CommandStep {
                label: format!("执行 {}", bat_name),
                program: "cmd.exe".into(),
                args,
                cwd: proj_dir,
                env,
                detached: false,
                behavior: StepBehavior::Normal,
            }],
        });
    }

    match task_id {
        "sync-all" => {
            let mut steps = Vec::new();
            if snapshot.health.has_git {
                steps.push(step_git_pull(false));
            }
            if snapshot.health.has_svn {
                steps.push(step_svn_update());
            }
            if steps.is_empty() {
                return Err("当前项目目录既没有 .git 也没有 .svn".into());
            }
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: if snapshot.health.has_svn {
                    "拉取 Git + SVN".into()
                } else {
                    "拉取 Git".into()
                },
                mode: TaskMode::Foreground,
                conflict_group: Some("vcs".into()),
                steps,
            })
        }

        "git-pull" => {
            let rebase = param_bool(params, "rebase", false);
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "拉取 Git".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("vcs".into()),
                steps: vec![step_git_pull(rebase)],
            })
        }

        "svn-update" => Ok(ExecutionPlan {
            task_id: task_id.into(),
            task_name: "拉取 SVN".into(),
            mode: TaskMode::Foreground,
            conflict_group: Some("vcs".into()),
            steps: vec![step_svn_update()],
        }),

        "build-editor" => {
            require_ubt()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "编译 Editor".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ue-build".into()),
                steps: vec![step_build_editor()],
            })
        }

        "build-ts" => {
            require_ts()?;
            let mut steps = Vec::new();
            if has_engine {
                steps.push(step_compile_script(true));
            }
            steps.push(step_build_ts());
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "编译 TypeScript".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ts-build".into()),
                steps,
            })
        }

        "compile-script" => {
            require_ue()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "生成脚本类型 (CompileScript)".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ts-build".into()),
                steps: vec![step_compile_script(false)],
            })
        }

        "launch-editor" => {
            require_ue()?;
            let compile = param_bool(params, "compile", false);
            let extra = split_extra_args(&param_text(params, "extraArgs"));
            if compile {
                require_ubt()?;
                Ok(ExecutionPlan {
                    task_id: task_id.into(),
                    task_name: "编译并启动 Editor".into(),
                    mode: TaskMode::Foreground,
                    conflict_group: Some("ue-build".into()),
                    steps: vec![
                        step_build_editor(),
                        step_launch_editor(true, false, extra),
                    ],
                })
            } else {
                Ok(ExecutionPlan {
                    task_id: task_id.into(),
                    task_name: "启动 Editor".into(),
                    mode: TaskMode::Detached,
                    conflict_group: None,
                    steps: vec![step_launch_editor(true, false, extra)],
                })
            }
        }

        "pipeline-full" => {
            require_ubt()?;
            require_ue()?;
            let mut steps = Vec::new();
            if snapshot.health.has_git {
                steps.push(step_git_pull(false));
            }
            if snapshot.health.has_svn {
                steps.push(step_svn_update());
            }
            steps.push(step_build_editor());
            if snapshot.health.has_ts_package {
                steps.push(step_compile_script(true));
                steps.push(step_build_ts());
            }
            steps.push(step_launch_editor(true, false, vec![]));
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "一键开工".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("pipeline".into()),
                steps,
            })
        }

        "launch-editor-client" => {
            require_ue()?;
            let mut args = vec![uproj, "-game".into(), "-skipcompile".into()];
            args.extend(split_extra_args(&param_text(params, "extraArgs")));
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "启动 Editor Client".into(),
                mode: TaskMode::Detached,
                conflict_group: None,
                steps: vec![CommandStep {
                    label: "启动 Editor Client".into(),
                    program: editor,
                    args,
                    cwd: proj_dir,
                    env: vec![],
                    detached: true,
                    behavior: StepBehavior::Normal,
                }],
            })
        }

        "ts-watch" => {
            require_ts()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "TypeScript Watch".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ts-build".into()),
                steps: vec![CommandStep {
                    label: "TypeScript Watch 监听中".into(),
                    program: "npm.cmd".into(),
                    args: vec!["run".into(), "dev".into()],
                    cwd: ts_root,
                    env: vec![],
                    detached: false,
                    behavior: StepBehavior::Normal,
                }],
            })
        }

        "ts-clean-build" => {
            require_ts()?;
            let mut steps = Vec::new();
            if has_engine {
                steps.push(step_compile_script(true));
            }
            steps.push(CommandStep {
                label: "清理 TS 缓存".into(),
                program: "npx.cmd".into(),
                args: vec![
                    "tsc".into(),
                    "--build".into(),
                    "./tsconfig.json".into(),
                    "--clean".into(),
                ],
                cwd: ts_root.clone(),
                env: vec![],
                detached: false,
                behavior: StepBehavior::Normal,
            });
            steps.push(step_build_ts());
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "清理并全量重编 TS".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ts-build".into()),
                steps,
            })
        }

        "ts-npm-ci" => {
            require_ts()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "同步 TypeScript 依赖".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ts-build".into()),
                steps: vec![CommandStep {
                    label: "执行 npm ci".into(),
                    program: "npm.cmd".into(),
                    args: vec!["ci".into()],
                    cwd: ts_root,
                    env: vec![],
                    detached: false,
                    behavior: StepBehavior::Normal,
                }],
            })
        }

        "cook-client" => {
            require_ubt()?;
            require_ue()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "Cook Client".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ue-build".into()),
                steps: vec![
                    step_build_editor(),
                    CommandStep {
                        label: "Cook WindowsClient".into(),
                        program: editor,
                        args: vec![
                            uproj,
                            "-run=Cook".into(),
                            "-TargetPlatform=WindowsClient".into(),
                            "-fileopenlog".into(),
                            "-ddc=DerivedDataBackendGraph".into(),
                            "-unversioned".into(),
                            "-skipeditorcontent".into(),
                            "-compressed".into(),
                        ],
                        cwd: proj_dir,
                        env: vec![],
                        detached: false,
                        behavior: StepBehavior::Normal,
                    },
                ],
            })
        }

        "cook-server" => {
            require_ue()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "Cook Server".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("ue-build".into()),
                steps: vec![CommandStep {
                    label: "Cook WindowsServer".into(),
                    program: editor,
                    args: vec![
                        uproj,
                        "-run=Cook".into(),
                        "-TargetPlatform=WindowsServer".into(),
                        "-fileopenlog".into(),
                        "-ddc=DerivedDataBackendGraph".into(),
                        "-unversioned".into(),
                        "-skipeditorcontent".into(),
                        "-compressed".into(),
                    ],
                    cwd: proj_dir,
                    env: vec![],
                    detached: false,
                    behavior: StepBehavior::Normal,
                }],
            })
        }

        "svn-cleanup" => Ok(ExecutionPlan {
            task_id: task_id.into(),
            task_name: "SVN Cleanup".into(),
            mode: TaskMode::Foreground,
            conflict_group: Some("vcs".into()),
            steps: vec![CommandStep {
                label: "执行 SVN Cleanup".into(),
                program: "svn".into(),
                args: vec!["cleanup".into()],
                cwd: proj_dir,
                env: vec![],
                detached: false,
                behavior: StepBehavior::Normal,
            }],
        }),

        "git-pull-ue" => {
            require_ue()?;
            Ok(ExecutionPlan {
                task_id: task_id.into(),
                task_name: "拉取 UnrealEngine Git".into(),
                mode: TaskMode::Foreground,
                conflict_group: Some("vcs-ue".into()),
                steps: vec![CommandStep {
                    label: "拉取 UnrealEngine Git (autostash)".into(),
                    program: "git".into(),
                    args: vec!["pull".into(), "--autostash".into(), "--no-edit".into()],
                    cwd: PathBuf::from(&snapshot.ue_root),
                    env: vec![("GIT_TERMINAL_PROMPT".into(), "0".into())],
                    detached: false,
                    behavior: StepBehavior::Normal,
                }],
            })
        }

        _ => Err(format!("未知任务 ID: {}", task_id)),
    }
}
