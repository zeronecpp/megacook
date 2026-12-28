use crate::catalog::{CommandStep, ExecutionPlan, StepBehavior};
use crate::models::{LogLine, TaskMode, TaskRunStatus, TaskRunSummary, TaskStreamEvent};
use crate::workspace::{decode_lossy, is_editor_running, scan_svn_conflicts, silent_command};
use std::collections::{BTreeSet, HashMap, VecDeque};
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};
use tauri::{AppHandle, Emitter};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
#[cfg(target_os = "windows")]
const DETACHED_PROCESS: u32 = 0x0000_0008;
#[cfg(target_os = "windows")]
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;

const MAX_RUN_HISTORY: usize = 30;
const MAX_LOGS_PER_RUN: usize = 5000;

struct ActiveControl {
    cancel_flag: Arc<AtomicBool>,
    current_pid: Arc<Mutex<Option<u32>>>,
    workspace_id: String,
    conflict_group: Option<String>,
}

struct RunnerState {
    next_run_seq: u64,
    runs: VecDeque<TaskRunSummary>,
    active: HashMap<String, ActiveControl>,
}

#[derive(Clone)]
pub struct TaskRunner {
    state: Arc<Mutex<RunnerState>>,
    compile_script_state_path: Arc<PathBuf>,
}

impl TaskRunner {
    pub fn new(config_dir: PathBuf) -> Self {
        Self {
            state: Arc::new(Mutex::new(RunnerState {
                next_run_seq: 1,
                runs: VecDeque::new(),
                active: HashMap::new(),
            })),
            compile_script_state_path: Arc::new(config_dir.join("compile_script_state.json")),
        }
    }

    pub fn list_runs(&self) -> Vec<TaskRunSummary> {
        self.state
            .lock()
            .map(|s| s.runs.iter().cloned().collect())
            .unwrap_or_default()
    }

    pub fn start_run(
        &self,
        app: AppHandle,
        workspace_id: String,
        workspace_name: String,
        plan: ExecutionPlan,
    ) -> Result<TaskRunSummary, String> {
        let now = now_ms();
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let current_pid: Arc<Mutex<Option<u32>>> = Arc::new(Mutex::new(None));

        let initial_summary = {
            let mut st = self
                .state
                .lock()
                .map_err(|_| "任务调度器状态锁异常".to_string())?;

            if let Some(group) = &plan.conflict_group {
                let conflict_exists = st.active.values().any(|ctrl| {
                    ctrl.workspace_id == workspace_id
                        && ctrl
                            .conflict_group
                            .as_deref()
                            .is_some_and(|active_g| groups_conflict(active_g, group))
                });
                if conflict_exists {
                    return Err(format!(
                        "项目「{}」已有冲突任务正在运行（{}），请等待完成或先点击停止",
                        workspace_name, group
                    ));
                }
            }

            let run_id = format!("run-{}-{}", st.next_run_seq, now);
            st.next_run_seq += 1;

            let first_label = plan
                .steps
                .first()
                .map(|s| s.label.clone())
                .unwrap_or_default();

            let summary = TaskRunSummary {
                run_id: run_id.clone(),
                workspace_id: Some(workspace_id.clone()),
                workspace_name: Some(workspace_name),
                task_id: plan.task_id.clone(),
                task_name: plan.task_name.clone(),
                status: TaskRunStatus::Running,
                started_at_ms: now,
                ended_at_ms: None,
                exit_code: None,
                current_step: 0,
                total_steps: plan.steps.len(),
                current_step_label: first_label,
                logs: Vec::new(),
            };

            st.runs.push_front(summary.clone());
            while st.runs.len() > MAX_RUN_HISTORY {
                st.runs.pop_back();
            }

            st.active.insert(
                run_id.clone(),
                ActiveControl {
                    cancel_flag: cancel_flag.clone(),
                    current_pid: current_pid.clone(),
                    workspace_id,
                    conflict_group: plan.conflict_group.clone(),
                },
            );

            summary
        };

        let _ = app.emit(
            "task-event",
            TaskStreamEvent::RunStarted {
                run: initial_summary.clone(),
            },
        );

        let runner_state = self.state.clone();
        let compile_state_path = self.compile_script_state_path.clone();
        let run_id = initial_summary.run_id.clone();

        thread::spawn(move || {
            execute_plan(
                app,
                runner_state,
                compile_state_path,
                run_id,
                plan,
                cancel_flag,
                current_pid,
            );
        });

        Ok(initial_summary)
    }

    pub fn cancel_run(&self, run_id: &str) -> Result<(), String> {
        let pid_to_kill = {
            let st = self
                .state
                .lock()
                .map_err(|_| "任务调度器状态锁异常".to_string())?;
            let Some(ctrl) = st.active.get(run_id) else {
                return Err("该任务未在运行中".into());
            };
            ctrl.cancel_flag.store(true, Ordering::SeqCst);
            ctrl.current_pid.lock().ok().and_then(|g| *g)
        };

        if let Some(pid) = pid_to_kill {
            kill_process_tree(pid);
        }

        Ok(())
    }
}

fn execute_plan(
    app: AppHandle,
    state: Arc<Mutex<RunnerState>>,
    compile_state_path: Arc<PathBuf>,
    run_id: String,
    plan: ExecutionPlan,
    cancel_flag: Arc<AtomicBool>,
    current_pid: Arc<Mutex<Option<u32>>>,
) {
    let total_steps = plan.steps.len();
    let mut seq: u64 = 1;
    let mut final_status = if plan.mode == TaskMode::Detached {
        TaskRunStatus::Launched
    } else {
        TaskRunStatus::Succeeded
    };
    let mut final_exit_code: Option<i32> = Some(0);

    for (idx, step) in plan.steps.iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            final_status = TaskRunStatus::Cancelled;
            final_exit_code = None;
            break;
        }

        update_step(&app, &state, &run_id, idx, total_steps, &step.label);

        let mut compile_script_ctx: Option<(PathBuf, String, String, Option<u64>, bool)> = None;
        let mut svn_win64_ctx: Option<(PathBuf, Arc<Mutex<BTreeSet<String>>>)> = None;
        match &step.behavior {
            StepBehavior::Normal => {}
            StepBehavior::SvnUpdateWithPluginWin64Exclude { project_root } => {
                svn_win64_ctx = Some((project_root.clone(), Arc::new(Mutex::new(BTreeSet::new()))));
            }
            StepBehavior::CompileScriptIfTsUpdated {
                project_root,
                ts_dir_rel,
                type_def_rel,
                ts_versions_rel,
                editor_typing_endpoint,
                editor_typing_payload,
            } => {
                let current_fp = compute_ts_fingerprint(project_root, ts_dir_rel);
                match should_run_compile_script(
                    compile_state_path.as_path(),
                    project_root,
                    type_def_rel,
                    ts_versions_rel.as_deref(),
                    &current_fp,
                ) {
                    Ok(reason) => {
                        push_log(
                            &app,
                            &state,
                            &run_id,
                            &mut seq,
                            "system",
                            format!("ℹ {}", reason),
                        );

                        if is_editor_running() {
                            if let Some(endpoint) = editor_typing_endpoint
                                .as_deref()
                                .map(str::trim)
                                .filter(|s| !s.is_empty())
                            {
                                match trigger_gen_dts_in_running_editor(
                                    endpoint,
                                    editor_typing_payload.as_deref(),
                                    &app,
                                    &state,
                                    &run_id,
                                    &mut seq,
                                    idx,
                                    total_steps,
                                    &cancel_flag,
                                ) {
                                    EditorGenOutcome::Succeeded => {
                                        let latest_fp =
                                            compute_ts_fingerprint(project_root, ts_dir_rel);
                                        save_ts_fingerprint(
                                            compile_state_path.as_path(),
                                            project_root,
                                            &latest_fp.hash,
                                        );
                                        continue;
                                    }
                                    EditorGenOutcome::Cancelled => {
                                        push_log(
                                            &app,
                                            &state,
                                            &run_id,
                                            &mut seq,
                                            "system",
                                            "■ 任务已被用户取消".into(),
                                        );
                                        final_status = TaskRunStatus::Cancelled;
                                        final_exit_code = None;
                                        break;
                                    }
                                    EditorGenOutcome::Unavailable(err) => {
                                        push_log(
                                            &app,
                                            &state,
                                            &run_id,
                                            &mut seq,
                                            "system",
                                            format!(
                                                "⚠ 无法通过运行中的 UnrealEditor 生成类型（{}），回退至 UnrealEditor-Cmd.exe -run=CompileScript",
                                                err
                                            ),
                                        );
                                    }
                                }
                            }
                        }

                        if !Path::new(&step.program).is_file() {
                            push_log(
                                &app,
                                &state,
                                &run_id,
                                &mut seq,
                                "system",
                                format!(
                                    "⏭ [{}/{}] 未找到 UnrealEditor-Cmd.exe ({})，跳过 CompileScript",
                                    idx + 1,
                                    total_steps,
                                    step.program
                                ),
                            );
                            continue;
                        }
                        let pre_dts = file_mtime_ms(&project_root.join(type_def_rel));
                        compile_script_ctx = Some((
                            project_root.clone(),
                            ts_dir_rel.clone(),
                            type_def_rel.clone(),
                            pre_dts,
                            true,
                        ));
                    }
                    Err(skip_reason) => {
                        push_log(
                            &app,
                            &state,
                            &run_id,
                            &mut seq,
                            "system",
                            format!("⏭ [{}/{}] {}", idx + 1, total_steps, skip_reason),
                        );
                        continue;
                    }
                }
            }
            StepBehavior::CompileScriptAlways {
                project_root,
                ts_dir_rel,
                type_def_rel,
                editor_typing_endpoint,
                editor_typing_payload,
            } => {
                if is_editor_running() {
                    if let Some(endpoint) = editor_typing_endpoint
                        .as_deref()
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        match trigger_gen_dts_in_running_editor(
                            endpoint,
                            editor_typing_payload.as_deref(),
                            &app,
                            &state,
                            &run_id,
                            &mut seq,
                            idx,
                            total_steps,
                            &cancel_flag,
                        ) {
                            EditorGenOutcome::Succeeded => {
                                let latest_fp = compute_ts_fingerprint(project_root, ts_dir_rel);
                                save_ts_fingerprint(
                                    compile_state_path.as_path(),
                                    project_root,
                                    &latest_fp.hash,
                                );
                                continue;
                            }
                            EditorGenOutcome::Cancelled => {
                                push_log(
                                    &app,
                                    &state,
                                    &run_id,
                                    &mut seq,
                                    "system",
                                    "■ 任务已被用户取消".into(),
                                );
                                final_status = TaskRunStatus::Cancelled;
                                final_exit_code = None;
                                break;
                            }
                            EditorGenOutcome::Unavailable(err) => {
                                push_log(
                                    &app,
                                    &state,
                                    &run_id,
                                    &mut seq,
                                    "system",
                                    format!(
                                        "⚠ 无法通过运行中的 UnrealEditor 生成类型（{}），回退至 UnrealEditor-Cmd.exe -run=CompileScript",
                                        err
                                    ),
                                );
                            }
                        }
                    }
                }
                let pre_dts = file_mtime_ms(&project_root.join(type_def_rel));
                compile_script_ctx = Some((
                    project_root.clone(),
                    ts_dir_rel.clone(),
                    type_def_rel.clone(),
                    pre_dts,
                    false,
                ));
            }
        }

        let cmd_str = format_command_line(step);
        push_log(
            &app,
            &state,
            &run_id,
            &mut seq,
            "system",
            format!(
                "▶ [{}/{}] {}  (cwd: {})",
                idx + 1,
                total_steps,
                step.label,
                step.cwd.display()
            ),
        );
        push_log(&app, &state, &run_id, &mut seq, "system", format!("$ {}", cmd_str));

        if step.detached {
            match spawn_detached(step) {
                Ok(pid) => {
                    push_log(
                        &app,
                        &state,
                        &run_id,
                        &mut seq,
                        "system",
                        format!("✓ 已在独立进程中启动 (PID: {})", pid),
                    );
                }
                Err(err) => {
                    push_log(
                        &app,
                        &state,
                        &run_id,
                        &mut seq,
                        "stderr",
                        format!("✗ 启动失败: {}", err),
                    );
                    final_status = TaskRunStatus::Failed;
                    final_exit_code = Some(-1);
                    break;
                }
            }
            continue;
        }

        let line_collector = svn_win64_ctx.as_ref().map(|(_, set)| set.clone());

        match run_foreground_step(
            &app,
            &state,
            &run_id,
            step,
            &mut seq,
            &cancel_flag,
            &current_pid,
            line_collector,
        ) {
            Ok(0) => {
                if let Some((project_root, ts_dir_rel, _, _, _)) = &compile_script_ctx {
                    let latest_fp = compute_ts_fingerprint(project_root, ts_dir_rel);
                    save_ts_fingerprint(
                        compile_state_path.as_path(),
                        project_root,
                        &latest_fp.hash,
                    );
                }
                if let Some((project_root, collected_dirs)) = &svn_win64_ctx {
                    if !cancel_flag.load(Ordering::SeqCst) {
                        handle_pulled_plugin_win64_dirs(
                            &app,
                            &state,
                            &run_id,
                            &mut seq,
                            project_root,
                            collected_dirs,
                        );

                        let remaining_conflicts = scan_svn_conflicts(project_root);
                        if !remaining_conflicts.is_empty() {
                            push_log(
                                &app,
                                &state,
                                &run_id,
                                &mut seq,
                                "stderr",
                                format!(
                                    "✗ 检测到 {} 个 SVN 冲突，已中止后续步骤，请先解决冲突：",
                                    remaining_conflicts.len()
                                ),
                            );
                            for c in &remaining_conflicts {
                                let kind_label = match c.kind.as_str() {
                                    "tree" => "树冲突",
                                    "property" => "属性冲突",
                                    "mixed" => "复合冲突",
                                    _ => "内容冲突",
                                };
                                let line = match &c.detail {
                                    Some(detail) => {
                                        format!("  [{}] {} ({})", kind_label, c.path, detail)
                                    }
                                    None => format!("  [{}] {}", kind_label, c.path),
                                };
                                push_log(&app, &state, &run_id, &mut seq, "stderr", line);
                            }
                            push_log(
                                &app,
                                &state,
                                &run_id,
                                &mut seq,
                                "system",
                                "ℹ 请通过 SVN 客户端或命令行 `svn resolve` 解决冲突后再继续（顶部冲突栏可一键定位文件）".into(),
                            );
                            final_status = TaskRunStatus::Failed;
                            final_exit_code = Some(1);
                            break;
                        }
                    }
                }
                push_log(
                    &app,
                    &state,
                    &run_id,
                    &mut seq,
                    "system",
                    format!("✓ 步骤完成: {}", step.label),
                );
            }
            Ok(code) => {
                if cancel_flag.load(Ordering::SeqCst) {
                    push_log(
                        &app,
                        &state,
                        &run_id,
                        &mut seq,
                        "system",
                        "■ 任务已被用户取消".into(),
                    );
                    final_status = TaskRunStatus::Cancelled;
                    final_exit_code = None;
                    break;
                }

                if let Some((project_root, ts_dir_rel, type_def_rel, pre_dts, continue_on_nonzero)) =
                    &compile_script_ctx
                {
                    let post_dts = file_mtime_ms(&project_root.join(type_def_rel));
                    let dts_updated = match (pre_dts, post_dts) {
                        (Some(before), Some(after)) => after > *before,
                        (None, Some(_)) => true,
                        _ => false,
                    };
                    if dts_updated {
                        let latest_fp = compute_ts_fingerprint(project_root, ts_dir_rel);
                        save_ts_fingerprint(
                            compile_state_path.as_path(),
                            project_root,
                            &latest_fp.hash,
                        );
                    }
                    if *continue_on_nonzero {
                        push_log(
                            &app,
                            &state,
                            &run_id,
                            &mut seq,
                            "system",
                            format!(
                                "⚠ CompileScript 退出码为 {}（继续执行后续步骤）",
                                code
                            ),
                        );
                        continue;
                    }
                }

                push_log(
                    &app,
                    &state,
                    &run_id,
                    &mut seq,
                    "stderr",
                    format!("✗ 步骤失败，退出码: {}", code),
                );
                final_status = TaskRunStatus::Failed;
                final_exit_code = Some(code);
                break;
            }
            Err(err) => {
                push_log(
                    &app,
                    &state,
                    &run_id,
                    &mut seq,
                    "stderr",
                    format!("✗ 无法启动进程: {}", err),
                );
                final_status = TaskRunStatus::Failed;
                final_exit_code = Some(-1);
                break;
            }
        }
    }

    let ended_at_ms = now_ms();

    {
        if let Ok(mut st) = state.lock() {
            st.active.remove(&run_id);
            if let Some(run) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
                run.status = final_status.clone();
                run.exit_code = final_exit_code;
                run.ended_at_ms = Some(ended_at_ms);
            }
        }
    }

    let _ = app.emit(
        "task-event",
        TaskStreamEvent::RunFinished {
            run_id,
            status: final_status,
            exit_code: final_exit_code,
            ended_at_ms,
        },
    );
}

fn spawn_detached(step: &CommandStep) -> Result<u32, String> {
    let mut cmd = Command::new(&step.program);
    cmd.args(&step.args)
        .current_dir(&step.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());

    for (k, v) in &step.env {
        cmd.env(k, v);
    }

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }

    let child = cmd.spawn().map_err(|e| e.to_string())?;
    Ok(child.id())
}

fn run_foreground_step(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    step: &CommandStep,
    seq: &mut u64,
    cancel_flag: &Arc<AtomicBool>,
    current_pid: &Arc<Mutex<Option<u32>>>,
    svn_win64_collector: Option<Arc<Mutex<BTreeSet<String>>>>,
) -> Result<i32, String> {
    let mut cmd = Command::new(&step.program);
    cmd.args(&step.args)
        .current_dir(&step.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    for (k, v) in &step.env {
        cmd.env(k, v);
    }

    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd.spawn().map_err(|e| e.to_string())?;
    let pid = child.id();

    if let Ok(mut guard) = current_pid.lock() {
        *guard = Some(pid);
    }

    // If cancelled right around spawn, kill immediately
    if cancel_flag.load(Ordering::SeqCst) {
        kill_process_tree(pid);
    }

    let shared_seq = Arc::new(Mutex::new(*seq));

    let stdout_handle = child.stdout.take().map(|out| {
        spawn_pipe_reader(
            out,
            "stdout".to_string(),
            app.clone(),
            state.clone(),
            run_id.to_string(),
            shared_seq.clone(),
            svn_win64_collector.clone(),
        )
    });

    let stderr_handle = child.stderr.take().map(|err| {
        spawn_pipe_reader(
            err,
            "stderr".to_string(),
            app.clone(),
            state.clone(),
            run_id.to_string(),
            shared_seq.clone(),
            None,
        )
    });

    let status = child.wait().map_err(|e| e.to_string())?;

    if let Some(h) = stdout_handle {
        let _ = h.join();
    }
    if let Some(h) = stderr_handle {
        let _ = h.join();
    }

    if let Ok(mut guard) = current_pid.lock() {
        *guard = None;
    }

    if let Ok(s) = shared_seq.lock() {
        *seq = *s;
    }

    Ok(status.code().unwrap_or(-1))
}

fn spawn_pipe_reader<R: Read + Send + 'static>(
    reader: R,
    stream: String,
    app: AppHandle,
    state: Arc<Mutex<RunnerState>>,
    run_id: String,
    shared_seq: Arc<Mutex<u64>>,
    svn_win64_collector: Option<Arc<Mutex<BTreeSet<String>>>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let mut buf_reader = BufReader::new(reader);
        let mut raw_line = Vec::with_capacity(256);

        loop {
            raw_line.clear();
            match buf_reader.read_until(b'\n', &mut raw_line) {
                Ok(0) => break,
                Ok(_) => {
                    while matches!(raw_line.last(), Some(b'\n' | b'\r')) {
                        raw_line.pop();
                    }
                    let text = decode_lossy(&raw_line);
                    if let Some(collector) = &svn_win64_collector {
                        if let Some(win64_dir) = extract_plugin_win64_dir(&text) {
                            if let Ok(mut set) = collector.lock() {
                                set.insert(win64_dir);
                            }
                        }
                    }
                    let line_seq = {
                        let mut guard = shared_seq.lock().unwrap_or_else(|e| e.into_inner());
                        let current = *guard;
                        *guard += 1;
                        current
                    };
                    append_log_entry(&app, &state, &run_id, line_seq, &stream, text);
                }
                Err(_) => break,
            }
        }
    })
}

fn update_step(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    step_index: usize,
    total_steps: usize,
    label: &str,
) {
    if let Ok(mut st) = state.lock() {
        if let Some(run) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.current_step = step_index;
            run.total_steps = total_steps;
            run.current_step_label = label.to_string();
        }
    }

    let _ = app.emit(
        "task-event",
        TaskStreamEvent::StepChanged {
            run_id: run_id.to_string(),
            step_index,
            total_steps,
            label: label.to_string(),
        },
    );
}

fn push_log(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    seq: &mut u64,
    stream: &str,
    text: String,
) {
    let current = *seq;
    *seq += 1;
    append_log_entry(app, state, run_id, current, stream, text);
}

fn append_log_entry(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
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

    if let Ok(mut st) = state.lock() {
        if let Some(run) = st.runs.iter_mut().find(|r| r.run_id == run_id) {
            run.logs.push(line.clone());
            if run.logs.len() > MAX_LOGS_PER_RUN {
                let overflow = run.logs.len() - MAX_LOGS_PER_RUN;
                run.logs.drain(0..overflow);
            }
        }
    }

    let _ = app.emit(
        "task-event",
        TaskStreamEvent::LogAppended {
            run_id: run_id.to_string(),
            line,
        },
    );
}

fn kill_process_tree(pid: u32) {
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

fn format_command_line(step: &CommandStep) -> String {
    let mut parts = vec![quote_if_needed(&step.program)];
    for arg in &step.args {
        parts.push(quote_if_needed(arg));
    }
    parts.join(" ")
}

fn quote_if_needed(s: &str) -> String {
    if s.contains(' ') && !s.starts_with('"') {
        format!("\"{}\"", s)
    } else {
        s.to_string()
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn groups_conflict(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    let is_pipe_member = |g: &str| matches!(g, "vcs" | "ue-build" | "ts-build" | "pipeline");
    (a == "pipeline" && is_pipe_member(b)) || (b == "pipeline" && is_pipe_member(a))
}

struct TsTreeFingerprint {
    hash: String,
    file_count: usize,
    max_mtime_ms: u64,
    latest_file: String,
}

fn compute_ts_fingerprint(project_root: &Path, ts_dir_rel: &str) -> TsTreeFingerprint {
    let ts_root = project_root.join(ts_dir_rel);
    let mut entries: Vec<(String, u64, u64)> = Vec::new();
    collect_ts_files(&ts_root, &ts_root, &mut entries);
    entries.sort_by(|a, b| a.0.cmp(&b.0));

    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut max_mtime_ms: u64 = 0;
    let mut latest_file = String::new();

    for (rel, len, mtime) in &entries {
        fnv1a_update(&mut hash, rel.as_bytes());
        fnv1a_update(&mut hash, &len.to_le_bytes());
        fnv1a_update(&mut hash, &mtime.to_le_bytes());
        if *mtime >= max_mtime_ms {
            max_mtime_ms = *mtime;
            latest_file = rel.clone();
        }
    }

    TsTreeFingerprint {
        hash: format!("{:016x}", hash),
        file_count: entries.len(),
        max_mtime_ms,
        latest_file,
    }
}

fn collect_ts_files(base: &Path, dir: &Path, out: &mut Vec<(String, u64, u64)>) {
    let Ok(read_dir) = fs::read_dir(dir) else {
        return;
    };
    for entry in read_dir.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if path.is_dir() {
            if name.eq_ignore_ascii_case("node_modules") || name.starts_with('.') {
                continue;
            }
            collect_ts_files(base, &path, out);
        } else if path.is_file() {
            let is_ts = path
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|ext| {
                    ext.eq_ignore_ascii_case("ts") || ext.eq_ignore_ascii_case("tsx")
                });
            if !is_ts {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0);
            let rel = path
                .strip_prefix(base)
                .unwrap_or(&path)
                .to_string_lossy()
                .replace('\\', "/");
            out.push((rel, meta.len(), mtime));
        }
    }
}

fn fnv1a_update(hash: &mut u64, bytes: &[u8]) {
    for &b in bytes {
        *hash ^= b as u64;
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn file_mtime_ms(path: &Path) -> Option<u64> {
    fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(UNIX_EPOCH)
        .ok()
        .map(|d| d.as_millis() as u64)
}

fn normalize_root_key(project_root: &Path) -> String {
    project_root
        .to_string_lossy()
        .replace('/', "\\")
        .trim_end_matches('\\')
        .to_ascii_lowercase()
}

fn load_ts_fingerprint(state_path: &Path, project_root: &Path) -> Option<String> {
    let raw = fs::read_to_string(state_path).ok()?;
    let map: HashMap<String, String> = serde_json::from_str(&raw).ok()?;
    map.get(&normalize_root_key(project_root)).cloned()
}

fn save_ts_fingerprint(state_path: &Path, project_root: &Path, hash: &str) {
    let mut map: HashMap<String, String> = fs::read_to_string(state_path)
        .ok()
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default();
    map.insert(normalize_root_key(project_root), hash.to_string());
    if let Some(parent) = state_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(&map) {
        let _ = fs::write(state_path, json);
    }
}

fn should_run_compile_script(
    state_path: &Path,
    project_root: &Path,
    type_def_rel: &str,
    ts_versions_rel: Option<&str>,
    current: &TsTreeFingerprint,
) -> Result<String, String> {
    let type_def_path = project_root.join(type_def_rel);
    let Some(ue_dts_mtime) = file_mtime_ms(&type_def_path) else {
        return Ok(format!(
            "未找到 {}，执行 CompileScript 生成类型",
            type_def_rel
        ));
    };

    if let Some(saved_hash) = load_ts_fingerprint(state_path, project_root) {
        if saved_hash != current.hash {
            return Ok(format!(
                "检测到 TypeScript 源码有更新（共 {} 个文件，最近修改: {}），先执行 CompileScript 生成类型",
                current.file_count, current.latest_file
            ));
        }
        return Err("TypeScript 源码自上次 CompileScript 后无更新，跳过类型生成".into());
    }

    let ts_versions_mtime = ts_versions_rel
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .and_then(|rel| file_mtime_ms(&project_root.join(rel)));
    let baseline = match ts_versions_mtime {
        Some(v) => ue_dts_mtime.min(v),
        None => ue_dts_mtime,
    };

    if current.max_mtime_ms > baseline {
        return Ok(format!(
            "检测到 TypeScript 源码较已生成类型更新（最近修改: {}），先执行 CompileScript 生成类型",
            current.latest_file
        ));
    }

    save_ts_fingerprint(state_path, project_root, &current.hash);
    Err("TypeScript 源码早于当前已生成类型，跳过 CompileScript".into())
}

/// Extract `Plugins\<...>\Binaries\Win64` from an `svn update` or `svn status` output line.
/// Deliberately matches only `Binaries\Win64` so `Source\...\lib\Win64` / `ThirdParty\...\Win64`
/// SDK libraries are never excluded.
fn extract_plugin_win64_dir(line: &str) -> Option<String> {
    let bytes = line.as_bytes();
    if bytes.len() < 6 {
        return None;
    }
    let prefix = &line[..5];
    // Must have an SVN status/action flag in the first 5 columns (A/U/G/C/E/R/D/M)
    let has_action = prefix
        .bytes()
        .any(|b| matches!(b, b'A' | b'U' | b'G' | b'C' | b'E' | b'R' | b'D' | b'M'));
    if !has_action {
        return None;
    }
    // Reject non-status lines like "Updated to revision ..." or "Summary of conflicts:"
    let valid_prefix = prefix.bytes().all(|b| {
        matches!(
            b,
            b' ' | b'A' | b'U' | b'G' | b'C' | b'E' | b'R' | b'D' | b'M' | b'B' | b'~' | b'!'
        )
    });
    if !valid_prefix {
        return None;
    }

    let raw_path = line[5..].trim();
    if raw_path.is_empty() {
        return None;
    }
    let normalized = raw_path.replace('/', "\\");
    let parts: Vec<&str> = normalized.split('\\').filter(|s| !s.is_empty()).collect();

    let plugins_idx = parts
        .iter()
        .position(|p| p.eq_ignore_ascii_case("Plugins"))?;
    let tail = &parts[plugins_idx..];

    for i in 1..tail.len().saturating_sub(1) {
        if tail[i].eq_ignore_ascii_case("Binaries") && tail[i + 1].eq_ignore_ascii_case("Win64") {
            return Some(tail[..=i + 1].join("\\"));
        }
    }

    None
}

fn scan_conflicted_plugin_win64_dirs(project_root: &Path) -> Vec<String> {
    let mut dirs = BTreeSet::new();
    let plugins_dir = project_root.join("Plugins");
    if !plugins_dir.is_dir() {
        return Vec::new();
    }
    let Ok(output) = silent_command("svn")
        .current_dir(project_root)
        .args(["status", "Plugins"])
        .output()
    else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = decode_lossy(&output.stdout);
    for line in text.lines() {
        let bytes = line.as_bytes();
        if bytes.len() < 8 {
            continue;
        }
        // Only auto-pick pre-existing conflicted entries (col 0, col 1, or col 6 == 'C')
        let is_conflicted = bytes[0] == b'C' || bytes[1] == b'C' || bytes[6] == b'C';
        if !is_conflicted {
            continue;
        }
        let path_part = line[8..].trim();
        let synthetic = format!("C    {}", path_part);
        if let Some(win64_dir) = extract_plugin_win64_dir(&synthetic) {
            dirs.insert(win64_dir);
        }
    }
    dirs.into_iter().collect()
}

fn handle_pulled_plugin_win64_dirs(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    seq: &mut u64,
    project_root: &Path,
    collected_dirs: &Arc<Mutex<BTreeSet<String>>>,
) {
    let mut targets: BTreeSet<String> = collected_dirs
        .lock()
        .map(|g| g.clone())
        .unwrap_or_default();

    for conflicted in scan_conflicted_plugin_win64_dirs(project_root) {
        targets.insert(conflicted);
    }

    if targets.is_empty() {
        return;
    }

    let total = targets.len();
    push_log(
        app,
        state,
        run_id,
        seq,
        "system",
        format!(
            "⚙ 检测到 {} 个 Plugins\\...\\Binaries\\Win64 目录拉取/冲突，自动使用 theirs 解决冲突并 exclude：",
            total
        ),
    );

    for (idx, rel_win64) in targets.into_iter().enumerate() {
        push_log(
            app,
            state,
            run_id,
            seq,
            "system",
            format!("  [{}/{}] 处理 {}", idx + 1, total, rel_win64),
        );

        // 1. Resolve file/binary conflicts accepting theirs-full
        run_svn_post_cmd(
            app,
            state,
            run_id,
            seq,
            project_root,
            &[
                "resolve",
                "--accept",
                "theirs-full",
                "-R",
                "--non-interactive",
                &rel_win64,
            ],
            true,
        );

        // 2. Revert versioned modifications / resolve tree conflicts on this Win64 dir so exclude succeeds
        run_svn_post_cmd(
            app,
            state,
            run_id,
            seq,
            project_root,
            &["revert", "-R", &rel_win64],
            true,
        );

        // 3. Exclude this Win64 folder from future SVN updates
        let exclude_ok = run_svn_post_cmd(
            app,
            state,
            run_id,
            seq,
            project_root,
            &[
                "update",
                "--set-depth",
                "exclude",
                "--non-interactive",
                &rel_win64,
            ],
            false,
        );

        if exclude_ok {
            push_log(
                app,
                state,
                run_id,
                seq,
                "system",
                format!("  ✓ 已排除 {}", rel_win64),
            );
        } else {
            push_log(
                app,
                state,
                run_id,
                seq,
                "stderr",
                format!("  ⚠ 排除 {} 失败，请查看上方 SVN 日志", rel_win64),
            );
        }
    }
}

fn run_svn_post_cmd(
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    seq: &mut u64,
    project_root: &Path,
    args: &[&str],
    ignore_tree_conflict_warn: bool,
) -> bool {
    push_log(
        app,
        state,
        run_id,
        seq,
        "system",
        format!("    $ svn {}", args.join(" ")),
    );
    match silent_command("svn").current_dir(project_root).args(args).output() {
        Ok(out) => {
            let stdout = decode_lossy(&out.stdout);
            for line in stdout.lines().filter(|l| !l.trim().is_empty()) {
                push_log(app, state, run_id, seq, "stdout", format!("    {}", line));
            }
            let stderr = decode_lossy(&out.stderr);
            for line in stderr.lines().filter(|l| !l.trim().is_empty()) {
                if ignore_tree_conflict_warn && (line.contains("W195024") || line.contains("E155027"))
                {
                    push_log(app, state, run_id, seq, "system", format!("    {}", line));
                } else {
                    push_log(app, state, run_id, seq, "stderr", format!("    {}", line));
                }
            }
            out.status.success()
        }
        Err(err) => {
            push_log(
                app,
                state,
                run_id,
                seq,
                "stderr",
                format!("    ✗ 执行 svn 失败: {}", err),
            );
            false
        }
    }
}

fn parse_http_endpoint(endpoint: &str) -> Result<(String, String), String> {
    let stripped = endpoint
        .trim()
        .strip_prefix("http://")
        .unwrap_or_else(|| endpoint.trim());
    let (host_port, path) = match stripped.find('/') {
        Some(idx) => (&stripped[..idx], &stripped[idx..]),
        None => (stripped, "/"),
    };
    if host_port.is_empty() {
        return Err(format!("无效的编辑器接口地址: {}", endpoint));
    }
    Ok((host_port.to_string(), path.to_string()))
}

enum EditorGenOutcome {
    Succeeded,
    Cancelled,
    Unavailable(String),
}

#[allow(clippy::too_many_arguments)]
fn trigger_gen_dts_in_running_editor(
    endpoint: &str,
    payload: Option<&str>,
    app: &AppHandle,
    state: &Arc<Mutex<RunnerState>>,
    run_id: &str,
    seq: &mut u64,
    idx: usize,
    total_steps: usize,
    cancel_flag: &Arc<AtomicBool>,
) -> EditorGenOutcome {
    let (host_port, req_path) = match parse_http_endpoint(endpoint) {
        Ok(v) => v,
        Err(e) => return EditorGenOutcome::Unavailable(e),
    };
    let addr: SocketAddr = match host_port.parse() {
        Ok(a) => a,
        Err(e) => return EditorGenOutcome::Unavailable(e.to_string()),
    };

    let mut stream = match TcpStream::connect_timeout(&addr, Duration::from_millis(800)) {
        Ok(s) => s,
        Err(e) => {
            return EditorGenOutcome::Unavailable(format!("连接 {} 失败: {}", host_port, e));
        }
    };

    let body = payload
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("{}");

    push_log(
        app,
        state,
        run_id,
        seq,
        "system",
        format!(
            "▶ [{}/{}] 检测到 UnrealEditor 已在运行，直接调用编辑器接口生成类型 (.d.ts)",
            idx + 1,
            total_steps
        ),
    );
    push_log(
        app,
        state,
        run_id,
        seq,
        "system",
        format!("$ POST http://{}{} {}", host_port, req_path, body),
    );

    let req = format!(
        "POST {} HTTP/1.1\r\nHost: {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
        req_path,
        host_port,
        body.len(),
        body
    );

    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    if let Err(e) = stream.write_all(req.as_bytes()) {
        return EditorGenOutcome::Unavailable(format!("发送请求失败: {}", e));
    }

    let _ = stream.set_read_timeout(Some(Duration::from_millis(500)));
    let deadline = Instant::now() + Duration::from_secs(300);
    let mut response_bytes = Vec::with_capacity(1024);
    let mut chunk = [0u8; 4096];

    loop {
        if cancel_flag.load(Ordering::SeqCst) {
            return EditorGenOutcome::Cancelled;
        }
        if Instant::now() > deadline {
            return EditorGenOutcome::Unavailable("等待编辑器生成类型超时 (300s)".into());
        }

        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                response_bytes.extend_from_slice(&chunk[..n]);
                if http_response_complete(&response_bytes) {
                    break;
                }
            }
            Err(e)
                if matches!(
                    e.kind(),
                    std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut
                ) =>
            {
                continue;
            }
            Err(e) => {
                return EditorGenOutcome::Unavailable(format!("读取编辑器响应失败: {}", e));
            }
        }
    }

    let raw = String::from_utf8_lossy(&response_bytes);
    let Some((headers, resp_body)) = raw.split_once("\r\n\r\n") else {
        return EditorGenOutcome::Unavailable("编辑器返回了无效的 HTTP 响应".into());
    };

    let status_line = headers.lines().next().unwrap_or("");
    let status_code: u16 = status_line
        .split_whitespace()
        .nth(1)
        .and_then(|s| s.parse().ok())
        .unwrap_or(0);

    let trimmed_body = resp_body.trim();
    if !trimmed_body.is_empty() {
        push_log(app, state, run_id, seq, "stdout", trimmed_body.to_string());
    }

    let json_ok = serde_json::from_str::<serde_json::Value>(trimmed_body)
        .ok()
        .and_then(|v| v.get("ok").and_then(|b| b.as_bool()))
        .unwrap_or(false);

    if (200..300).contains(&status_code) && json_ok {
        push_log(
            app,
            state,
            run_id,
            seq,
            "system",
            "✓ 编辑器已完成 TS 类型生成 (ue.d.ts / cpp/index.d.ts)".into(),
        );
        EditorGenOutcome::Succeeded
    } else {
        EditorGenOutcome::Unavailable(format!(
            "HTTP {} {}",
            status_code,
            if trimmed_body.is_empty() {
                status_line
            } else {
                trimmed_body
            }
        ))
    }
}

fn http_response_complete(buf: &[u8]) -> bool {
    let Some(header_end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
        return false;
    };
    let headers = String::from_utf8_lossy(&buf[..header_end]);
    let body_len = buf.len().saturating_sub(header_end + 4);
    for line in headers.lines() {
        if let Some((name, value)) = line.split_once(':') {
            if name.trim().eq_ignore_ascii_case("content-length") {
                if let Ok(expected) = value.trim().parse::<usize>() {
                    return body_len >= expected;
                }
            }
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::extract_plugin_win64_dir;

    #[test]
    fn extracts_plugin_binaries_win64_and_skips_thirdparty() {
        assert_eq!(
            extract_plugin_win64_dir(r"U    Plugins\PluginA\Binaries\Win64\UnrealEditor-PluginA.dll"),
            Some(r"Plugins\PluginA\Binaries\Win64".to_string())
        );
        assert_eq!(
            extract_plugin_win64_dir(r"C    Plugins\ScriptBridge\Binaries\Win64\UnrealEditor-ScriptBridge.pdb"),
            Some(r"Plugins\ScriptBridge\Binaries\Win64".to_string())
        );
        assert_eq!(
            extract_plugin_win64_dir(r"   C Plugins\Bar\Binaries\Win64"),
            Some(r"Plugins\Bar\Binaries\Win64".to_string())
        );
        assert_eq!(
            extract_plugin_win64_dir(
                r"A    Plugins\Vendor\EditorBridge\Binaries\Win64\UnrealEditor.modules"
            ),
            Some(r"Plugins\Vendor\EditorBridge\Binaries\Win64".to_string())
        );
        assert_eq!(
            extract_plugin_win64_dir(
                r"U    Plugins\ScriptBridge\ThirdParty\v8\Lib\Win64\v8.lib"
            ),
            None
        );
        assert_eq!(
            extract_plugin_win64_dir(r"U    Plugins\CoreSdk\Source\CoreSdk\lib\Win64\core.lib"),
            None
        );
        assert_eq!(extract_plugin_win64_dir("Updated to revision 100."), None);
    }
}
