mod acp;
mod ade;
mod catalog;
mod cloud_file;
mod cloud_export;
mod codex_app_server;
mod file_open;
mod document;
mod models;
mod project_config;
mod runner;
mod workspace;

use crate::ade::{
    AddCommentRequest, AdeManager, AdeSnapshot, AgentProfile, AgentRun, CheckRuntimesRequest,
    CreateIssueRequest, DispatchAgentRequest, ImageAttachment, Issue, IssueStatus,
    ListProviderModelsRequest, ProviderModelsResponse, RemoteUpdateResult, RuntimeUpdateInfo,
    SaveAgentRequest, SaveImageAttachmentRequest, SshConfigHost, SshTestResult,
    TestSshAgentRequest, UpdateIssueRequest, UpdateRemoteRuntimeRequest, WorkspaceDiffInfo,
    WorkspaceFileDiff, get_workspace_diff, get_workspace_file_diff, list_ssh_config_hosts,
    test_ssh_agent,
};
use crate::codex_app_server::{
    discover_codex_cloud_environments, CodexCloudEnvironment,
};
use crate::catalog::{build_catalog, build_execution_plan};
use crate::models::{
    RunTaskRequest, SaveWorkspaceRequest, TaskCatalogResponse, TaskRunSummary, WorkspaceConfig,
    WorkspaceListResponse, WorkspaceSnapshot,
};
use crate::runner::TaskRunner;
use crate::workspace::{silent_command, WorkspaceManager};
use std::collections::HashMap;
use std::path::PathBuf;
use tauri::{AppHandle, Manager, State};

struct AppState {
    workspace: WorkspaceManager,
    runner: TaskRunner,
    ade: AdeManager,
}

#[tauri::command]
async fn list_workspaces(state: State<'_, AppState>) -> Result<WorkspaceListResponse, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let resp = ws.list_response(true);
        if let Some(active) = resp
            .snapshots
            .iter()
            .find(|s| s.workspace_id == resp.active_workspace_id)
        {
            ade.set_project_config(active.project_config.clone());
        }
        resp
    })
    .await
    .map_err(|e| format!("读取工作空间列表失败: {}", e))
}

#[tauri::command]
async fn save_workspace(
    request: SaveWorkspaceRequest,
    state: State<'_, AppState>,
) -> Result<WorkspaceListResponse, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let (_, resp) = ws.save_workspace(request)?;
        if let Some(active) = resp
            .snapshots
            .iter()
            .find(|s| s.workspace_id == resp.active_workspace_id)
        {
            ade.set_project_config(active.project_config.clone());
        }
        Ok(resp)
    })
    .await
    .map_err(|e| format!("保存工作空间失败: {}", e))?
}

#[tauri::command]
async fn delete_workspace(
    workspace_id: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceListResponse, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let resp = ws.delete_workspace(&workspace_id)?;
        if let Some(active) = resp
            .snapshots
            .iter()
            .find(|s| s.workspace_id == resp.active_workspace_id)
        {
            ade.set_project_config(active.project_config.clone());
        }
        Ok(resp)
    })
    .await
    .map_err(|e| format!("删除工作空间失败: {}", e))?
}

#[tauri::command]
async fn set_active_workspace(
    workspace_id: String,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.set_active_workspace(&workspace_id)?;
        ade.set_project_config(snap.project_config.clone());
        Ok(snap)
    })
    .await
    .map_err(|e| format!("切换活动工作空间失败: {}", e))?
}

#[tauri::command]
async fn get_workspace_snapshot(
    workspace_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.snapshot_for(workspace_id.as_deref());
        if workspace_id.is_none() || workspace_id.as_deref() == Some(ws.active_workspace_id().as_str()) {
            ade.set_project_config(snap.project_config.clone());
        }
        snap
    })
    .await
    .map_err(|e| format!("读取工作区状态失败: {}", e))
}

#[tauri::command]
async fn update_workspace_config(
    config: WorkspaceConfig,
    state: State<'_, AppState>,
) -> Result<WorkspaceSnapshot, String> {
    let ws = state.workspace.clone();
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.update_config(config)?;
        ade.set_project_config(snap.project_config.clone());
        Ok(snap)
    })
    .await
    .map_err(|e| format!("更新工作区配置失败: {}", e))?
}

#[tauri::command]
async fn list_tasks(
    workspace_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<TaskCatalogResponse, String> {
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = ws.snapshot_light_for(workspace_id.as_deref());
        if !snapshot.workspace_target.is_local() {
            return TaskCatalogResponse {
                tasks: Vec::new(),
                discovered_bats: Vec::new(),
            };
        }
        build_catalog(&snapshot)
    })
    .await
    .map_err(|e| format!("加载任务目录失败: {}", e))
}

#[tauri::command]
async fn run_task(
    request: RunTaskRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<TaskRunSummary, String> {
    let ws = state.workspace.clone();
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snapshot = ws.snapshot_light_for(request.workspace_id.as_deref());
        if !snapshot.workspace_target.is_local() {
            return Err("工程台任务仅支持本地目录工作空间".into());
        }
        let plan = build_execution_plan(&request.task_id, &request.params, &snapshot)?;
        runner.start_run(app, snapshot.workspace_id, snapshot.workspace_name, plan)
    })
    .await
    .map_err(|e| format!("启动任务失败: {}", e))?
}

#[tauri::command]
async fn cancel_task(run_id: String, state: State<'_, AppState>) -> Result<(), String> {
    let runner = state.runner.clone();
    tauri::async_runtime::spawn_blocking(move || runner.cancel_run(&run_id))
        .await
        .map_err(|e| format!("取消任务失败: {}", e))?
}

#[tauri::command]
fn get_task_runs(state: State<'_, AppState>) -> Vec<TaskRunSummary> {
    state.runner.list_runs()
}

#[tauri::command]
async fn open_cloud_file(
    app: AppHandle,
    state: State<'_, AppState>,
    run_id: String,
    action: String,
    path: String,
) -> Result<Option<document::Preview>, String> {
    let session = state.ade.cloud_thread_for_run(&run_id, action == "export")?;
    tauri::async_runtime::spawn_blocking(move || {
        cloud_file::handle(&app, &session, &action, &path)
    })
    .await
    .map_err(|e| format!("打开云端文件失败: {e}"))?
}

#[tauri::command]
async fn preview_document(
    app: AppHandle,
    state: State<'_, AppState>,
    path: Option<String>,
    action: String,
    workspace_id: Option<String>,
) -> Result<Option<document::Preview>, String> {
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        document::handle(&app, &ws.project_root_for(workspace_id.as_deref()), path.as_deref(), &action)
    }).await.map_err(|e| format!("读取文档失败: {e}"))?
}

#[tauri::command]
async fn open_workspace_file(
    path: String,
    line: Option<u32>,
    column: Option<u32>,
    workspace_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        file_open::open(&ws.project_root_for(workspace_id.as_deref()), &path, line, column)
    })
    .await
    .map_err(|e| format!("打开文件失败: {}", e))?
}

#[tauri::command]
fn open_path(path: String) -> Result<(), String> {
    let target = PathBuf::from(&path);
    #[cfg(target_os = "windows")]
    {
        if target.is_file() {
            silent_command("explorer.exe")
                .arg(format!("/select,{}", target.display()))
                .spawn()
                .map_err(|e| format!("无法在资源管理器中定位文件: {}", e))?;
            return Ok(());
        }

        // If a conflicted/deleted path doesn't exist, fall back to the nearest existing ancestor folder
        let mut dir_to_open = target.clone();
        while !dir_to_open.exists() {
            let Some(parent) = dir_to_open.parent() else {
                return Err(format!("路径不存在: {}", path));
            };
            dir_to_open = parent.to_path_buf();
        }

        silent_command("cmd.exe")
            .args(["/D", "/C", "start", "", &dir_to_open.to_string_lossy()])
            .spawn()
            .map_err(|e| format!("无法打开路径: {}", e))?;
    }
    #[cfg(not(target_os = "windows"))]
    {
        if !target.exists() {
            return Err(format!("路径不存在: {}", path));
        }
    }
    Ok(())
}

#[tauri::command]
async fn ade_get_snapshot(state: State<'_, AppState>) -> Result<AdeSnapshot, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.snapshot())
        .await
        .map_err(|e| format!("读取 ADE 看板状态失败: {}", e))
}

#[tauri::command]
async fn ade_create_issue(
    request: CreateIssueRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Issue, String> {
    let ade = state.ade.clone();
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.snapshot_light_for(request.workspace_id.as_deref());
        ade.create_issue(&app, &snap, request)
    })
    .await
    .map_err(|e| format!("创建 Issue 失败: {}", e))?
}

#[tauri::command]
async fn ade_update_issue(
    request: UpdateIssueRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Issue, String> {
    let ade = state.ade.clone();
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ws_id = request
            .workspace_id
            .clone()
            .or_else(|| ade.issue_workspace_id(&request.id));
        let snap = ws.snapshot_light_for(ws_id.as_deref());
        ade.update_issue(&app, &snap, request)
    })
    .await
    .map_err(|e| format!("更新 Issue 失败: {}", e))?
}

#[tauri::command]
async fn ade_archive_status_issues(
    status: IssueStatus,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<usize, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.archive_status_issues(&app, status))
        .await
        .map_err(|e| format!("批量归档 Issue 失败: {}", e))?
}

#[tauri::command]
async fn ade_delete_issue(
    issue_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.delete_issue(&app, &issue_id))
        .await
        .map_err(|e| format!("删除 Issue 失败: {}", e))?
}

#[tauri::command]
async fn ade_add_comment(
    request: AddCommentRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Issue, String> {
    let ade = state.ade.clone();
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ws_id = ade.issue_workspace_id(&request.issue_id);
        let snap = ws.snapshot_light_for(ws_id.as_deref());
        ade.add_comment(&app, &snap, request)
    })
    .await
    .map_err(|e| format!("发表评论失败: {}", e))?
}

#[tauri::command]
async fn ade_save_agent(
    request: SaveAgentRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AgentProfile, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.save_agent(&app, request))
        .await
        .map_err(|e| format!("保存 Agent 配置失败: {}", e))?
}

#[tauri::command]
async fn ade_delete_agent(
    agent_id: String,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.delete_agent(&app, &agent_id))
        .await
        .map_err(|e| format!("删除 Agent 失败: {}", e))?
}

#[tauri::command]
async fn ade_set_handoffs(
    handoffs: HashMap<IssueStatus, String>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<HashMap<IssueStatus, String>, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.set_handoffs(&app, handoffs))
        .await
        .map_err(|e| format!("保存工作流交接规则失败: {}", e))?
}

#[tauri::command]
async fn ade_dispatch_agent(
    request: DispatchAgentRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<AgentRun, String> {
    let ade = state.ade.clone();
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let ws_id = ade.issue_workspace_id(&request.issue_id);
        let snap = ws.snapshot_light_for(ws_id.as_deref());
        ade.dispatch_agent(&app, &snap, request)
    })
    .await
    .map_err(|e| format!("派发 Agent 失败: {}", e))?
}

#[tauri::command]
async fn ade_cancel_agent_run(
    run_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.cancel_run(&run_id))
        .await
        .map_err(|e| format!("停止 Agent 运行失败: {}", e))?
}

#[tauri::command]
async fn ade_steer_agent_run(
    run_id: String,
    message: String,
    attachments: Option<Vec<ImageAttachment>>,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ade = state.ade.clone();
    let imgs = attachments.unwrap_or_default();
    tauri::async_runtime::spawn_blocking(move || ade.steer_run(&app, &run_id, message, imgs))
        .await
        .map_err(|e| format!("中途插话失败: {}", e))?
}

#[tauri::command]
async fn ade_save_image_attachment(
    request: SaveImageAttachmentRequest,
    state: State<'_, AppState>,
) -> Result<ImageAttachment, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.save_image_attachment(request))
        .await
        .map_err(|e| format!("保存图片附件失败: {}", e))?
}

#[tauri::command]
async fn ade_read_image_attachment(
    path: String,
    state: State<'_, AppState>,
) -> Result<String, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.read_image_attachment(&path))
        .await
        .map_err(|e| format!("读取图片附件失败: {}", e))?
}

#[tauri::command]
async fn ade_get_workspace_diff(
    workspace_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<WorkspaceDiffInfo, String> {
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.snapshot_light_for(workspace_id.as_deref());
        if !snap.workspace_target.is_local() {
            return WorkspaceDiffInfo {
                available: false,
                branch: String::new(),
                changed_files: Vec::new(),
                diff_stat: String::new(),
            };
        }
        get_workspace_diff(&snap)
    })
    .await
    .map_err(|e| format!("读取 Git Diff 失败: {}", e))
}

#[tauri::command]
async fn ade_get_file_diff(
    path: String,
    workspace_id: Option<String>,
    state: State<'_, AppState>,
) -> Result<WorkspaceFileDiff, String> {
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.snapshot_light_for(workspace_id.as_deref());
        if !snap.workspace_target.is_local() {
            return WorkspaceFileDiff {
                path,
                available: false,
                is_untracked: false,
                is_binary: false,
                truncated: false,
                diff: String::new(),
            };
        }
        get_workspace_file_diff(&snap, &path)
    })
    .await
    .map_err(|e| format!("读取文件 Git Diff 失败: {}", e))
}

#[tauri::command]
async fn ade_list_provider_models(
    request: ListProviderModelsRequest,
    state: State<'_, AppState>,
) -> Result<ProviderModelsResponse, String> {
    let ade = state.ade.clone();
    let ws = state.workspace.clone();
    tauri::async_runtime::spawn_blocking(move || {
        let snap = ws.snapshot_light();
        ade.list_provider_models(&snap, request)
    })
    .await
    .map_err(|e| format!("读取模型列表失败: {}", e))
}

#[tauri::command]
async fn ade_list_ssh_config_hosts() -> Result<Vec<SshConfigHost>, String> {
    tauri::async_runtime::spawn_blocking(list_ssh_config_hosts)
        .await
        .map_err(|e| format!("读取 ~/.ssh/config 失败: {}", e))
}

#[tauri::command]
async fn ade_test_ssh_agent(
    request: TestSshAgentRequest,
    state: State<'_, AppState>,
) -> Result<SshTestResult, String> {
    let rt_cfg = state.ade.project_config().runtimes;
    tauri::async_runtime::spawn_blocking(move || test_ssh_agent(request, &rt_cfg))
        .await
        .map_err(|e| format!("测试 SSH 连接失败: {}", e))
}

#[tauri::command]
async fn ade_check_and_update_runtimes(
    request: CheckRuntimesRequest,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<Vec<RuntimeUpdateInfo>, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.check_and_update_runtimes(&app, request))
        .await
        .map_err(|e| format!("检查/更新 Agent CLI 失败: {}", e))
}

#[tauri::command]
async fn ade_set_auto_update_runtimes(
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.set_auto_update_runtimes(&app, enabled))
        .await
        .map_err(|e| format!("保存自动更新设置失败: {}", e))?
}

#[tauri::command]
async fn ade_set_auto_resume_on_quota(
    enabled: bool,
    app: AppHandle,
    state: State<'_, AppState>,
) -> Result<bool, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.set_auto_resume_on_quota(&app, enabled))
        .await
        .map_err(|e| format!("保存额度自动续跑设置失败: {}", e))?
}

#[tauri::command]
async fn ade_resume_waiting_run_now(
    run_id: String,
    state: State<'_, AppState>,
) -> Result<(), String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.resume_waiting_run_now(&run_id))
        .await
        .map_err(|e| format!("触发立即重试失败: {}", e))?
}

#[tauri::command]
async fn ade_update_remote_runtime(
    request: UpdateRemoteRuntimeRequest,
    state: State<'_, AppState>,
) -> Result<RemoteUpdateResult, String> {
    let ade = state.ade.clone();
    tauri::async_runtime::spawn_blocking(move || ade.update_remote_runtime(request))
        .await
        .map_err(|e| format!("更新远程 Agent CLI 失败: {}", e))
}

#[tauri::command]
async fn ade_list_codex_cloud_environments() -> Result<Vec<CodexCloudEnvironment>, String> {
    tauri::async_runtime::spawn_blocking(discover_codex_cloud_environments)
        .await
        .map_err(|e| format!("读取 Codex Cloud 环境列表失败: {}", e))
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let config_dir = app
                .path()
                .app_config_dir()
                .unwrap_or_else(|_| std::env::temp_dir().join("megacook"));

            let workspace = WorkspaceManager::new(config_dir.clone());
            let initial_project_config = workspace.snapshot_light().project_config;
            let runner = TaskRunner::new(config_dir.clone());
            let ade = AdeManager::new(config_dir, initial_project_config);
            ade.migrate_legacy_workspaces(&workspace);
            ade.recover_detached_remote_runs(app.handle().clone());
            ade.recover_quota_waiting_runs(app.handle().clone(), workspace.clone());

            app.manage(AppState {
                workspace,
                runner,
                ade,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_workspaces,
            save_workspace,
            delete_workspace,
            set_active_workspace,
            get_workspace_snapshot,
            update_workspace_config,
            list_tasks,
            run_task,
            cancel_task,
            get_task_runs,
            open_path,
            open_workspace_file,
            open_cloud_file,
            preview_document,
            ade_get_snapshot,
            ade_create_issue,
            ade_update_issue,
            ade_archive_status_issues,
            ade_delete_issue,
            ade_add_comment,
            ade_save_agent,
            ade_delete_agent,
            ade_set_handoffs,
            ade_dispatch_agent,
            ade_cancel_agent_run,
            ade_steer_agent_run,
            ade_save_image_attachment,
            ade_read_image_attachment,
            ade_get_workspace_diff,
            ade_get_file_diff,
            ade_list_provider_models,
            ade_list_ssh_config_hosts,
            ade_test_ssh_agent,
            ade_check_and_update_runtimes,
            ade_set_auto_update_runtimes,
            ade_set_auto_resume_on_quota,
            ade_resume_waiting_run_now,
            ade_update_remote_runtime,
            ade_list_codex_cloud_environments
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
