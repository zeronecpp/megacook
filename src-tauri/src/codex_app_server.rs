//! First-class official OpenAI `codex app-server --stdio` client.
//!
//! Implements the officially recommended bidirectional JSON-RPC protocol for embedding
//! OpenAI Codex inside IDE / desktop workbenches:
//! - Persistent `codex app-server --stdio` process with zero cold-start across supervised rounds
//! - Official `initialize` -> `initialized` -> `thread/start` / `thread/resume` -> `turn/start`
//! - Native mid-turn `turn/steer` (injects human guidance without interrupting the active turn)
//! - Native `turn/interrupt` graceful cancellation
//! - Real-time protocol-level approval guard (`item/commandExecution/requestApproval`,
//!   `item/fileChange/requestApproval`, `item/permissions/requestApproval`) sharing the exact
//!   same deterministic safety policy as `crate::acp`
//! - Per-turn `outputSchema` support for guaranteed JSON Supervisor verdicts
//! - Live `model/list` model discovery

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use crate::acp::{
    evaluate_guard_rules, AcpPermissionDecision, AcpPermissionPolicy, AcpTurnResult,
    AcpTurnStopKind, AnomalyTracker, StructuredQuotaHint,
};
use crate::ade::{
    active_codex_cloud, kill_process_tree, resolve_cli_on_machine, split_shell_args,
    wrap_windows_executable, AgentProfile, AgentProvider, ModelOption, RuntimeInfo, SteerPayload,
};

#[derive(Debug, Clone)]
pub struct CodexAppServerLaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    turn_options: CodexTurnOptions,
    pub preview: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CodexTurnOptions {
    pub effort: Option<String>,
    pub service_tier: Option<String>,
}

impl CodexTurnOptions {
    /// Dedicated flags take precedence over saved -c overrides, as in codex exec.
    pub fn parse(tokens: &[String]) -> Self {
        let mut config = Self::default();
        let mut flags = Self::default();
        let mut iter = tokens.iter();
        while let Some(token) = iter.next() {
            let (flag, inline) = token.split_once('=').map_or((token.as_str(), None), |(k, v)| (k, Some(v)));
            if !matches!(flag, "-c" | "--config" | "--effort" | "--service-tier") {
                continue;
            }
            let Some(raw) = inline.or_else(|| iter.next().map(String::as_str)) else {
                break;
            };
            let (target, value) = match flag {
                "--effort" => (&mut flags.effort, raw),
                "--service-tier" => (&mut flags.service_tier, raw),
                _ => match raw.split_once('=') {
                    Some((key, v)) if key.trim() == "model_reasoning_effort" => (&mut config.effort, v),
                    Some((key, v)) if key.trim() == "service_tier" => (&mut config.service_tier, v),
                    _ => continue,
                },
            };
            let value = value.trim().trim_matches(['"', '\'']);
            if !value.is_empty() {
                *target = Some(value.to_string());
            }
        }
        let tier = flags.service_tier.or(config.service_tier);
        Self {
            effort: flags.effort.or(config.effort),
            service_tier: tier.map(|t| if t == "fast" { "priority".into() } else { t }),
        }
    }

    fn apply(&self, params: &mut Value) {
        if let Some(effort) = &self.effort {
            params["effort"] = json!(effort);
        }
        if let Some(tier) = &self.service_tier {
            params["serviceTier"] = json!(tier);
        }
    }
}

enum IncomingRpc {
    Message(Value),
    StderrLine(String),
    Eof,
}

/// Resolves an official local OpenAI `codex` binary into a `codex app-server --stdio` launch spec.
/// Returns `None` for non-Codex providers, SSH remote agents, or when `codex` is not installed locally.
pub fn resolve_codex_app_server_spec(
    agent: &AgentProfile,
    runtimes: &[RuntimeInfo],
) -> Option<CodexAppServerLaunchSpec> {
    if agent.provider != AgentProvider::Codex {
        return None;
    }
    if agent
        .ssh
        .as_ref()
        .is_some_and(|s| s.enabled && !s.host.trim().is_empty())
    {
        return None;
    }
    if active_codex_cloud(agent).is_some() {
        return None;
    }

    let cached = runtimes
        .iter()
        .find(|r| r.provider == AgentProvider::Codex && r.available)
        .and_then(|r| r.resolved_path.clone());
    let exe = match cached {
        Some(ref p) if Path::new(p).is_file() => p.clone(),
        fallback => resolve_cli_on_machine("codex").or(fallback)?,
    };

    let (program, args) = build_codex_app_server_command(&exe);
    let turn_options = CodexTurnOptions::parse(&split_shell_args(&agent.extra_args));
    let mut notes = Vec::new();
    if !agent.model.trim().is_empty() {
        notes.push(format!("model={}", agent.model.trim()));
    }
    if let Some(ref eff) = turn_options.effort {
        notes.push(format!("effort={}", eff));
    }
    if let Some(ref tier) = turn_options.service_tier {
        notes.push(format!("service_tier={}", tier));
    }
    let note_suffix = if notes.is_empty() {
        String::new()
    } else {
        format!(" [{}]", notes.join(", "))
    };
    Some(CodexAppServerLaunchSpec {
        program,
        args,
        turn_options,
        preview: format!("codex app-server --stdio{}", note_suffix),
    })
}

/// Builds a direct `(program, args)` tuple to launch `<codex> app-server --stdio`.
/// On Windows, npm-installed `codex.ps1` / `codex.cmd` shims buffer stdin when piped through
/// PowerShell (`$MyInvocation.ExpectingInput`), which stalls bidirectional JSON-RPC.
/// When a `.ps1`/`.cmd` npm wrapper points to a `.js` entrypoint, we launch `node.exe <entry.js>`
/// directly so stdio streams immediately without buffering.
pub fn build_codex_app_server_command(exe_path: &str) -> (String, Vec<String>) {
    let base_args = vec!["app-server".to_string(), "--stdio".to_string()];

    #[cfg(target_os = "windows")]
    {
        let lower = exe_path.to_ascii_lowercase();
        if lower.ends_with(".ps1") || lower.ends_with(".cmd") || lower.ends_with(".bat") {
            if let Some((node_bin, entry_js)) = unwrap_windows_npm_shim(exe_path) {
                let mut args = vec![entry_js];
                args.extend(base_args);
                return (node_bin, args);
            }
        }
        if lower.ends_with(".exe") {
            return (exe_path.to_string(), base_args);
        }
        wrap_windows_executable(exe_path, base_args)
    }

    #[cfg(not(target_os = "windows"))]
    {
        let _ = wrap_windows_executable;
        (exe_path.to_string(), base_args)
    }
}

/// Parses an npm-generated `.ps1` or `.cmd` shim to extract `(node_executable, script_js_path)`.
pub(crate) fn unwrap_windows_npm_shim(shim_path: &str) -> Option<(String, String)> {
    let path = Path::new(shim_path);
    let basedir = path.parent()?;
    let content = std::fs::read_to_string(path).ok()?;
    let rel_js = extract_npm_shim_js_target(&content)?;
    let full_js = basedir.join(rel_js.replace('/', "\\"));
    if !full_js.is_file() {
        return None;
    }
    let bundled_node = basedir.join("node.exe");
    let node_bin = if bundled_node.is_file() {
        bundled_node.to_string_lossy().to_string()
    } else {
        "node.exe".to_string()
    };
    Some((node_bin, full_js.to_string_lossy().to_string()))
}

pub(crate) fn extract_npm_shim_js_target(content: &str) -> Option<String> {
    for token in content.split('"') {
        let trimmed = token.trim();
        let rel = trimmed
            .strip_prefix("$basedir/")
            .or_else(|| trimmed.strip_prefix("$basedir\\"))
            .or_else(|| trimmed.strip_prefix("%dp0%\\"))
            .or_else(|| trimmed.strip_prefix("%dp0%/"))
            .or_else(|| trimmed.strip_prefix("%~dp0\\"))
            .or_else(|| trimmed.strip_prefix("%~dp0/"));
        if let Some(r) = rel {
            let low = r.to_ascii_lowercase();
            if low.ends_with(".js") || low.ends_with(".mjs") || low.ends_with(".cjs") {
                return Some(r.to_string());
            }
        }
    }
    None
}

/// Official JSON Schema for Stage C Supervisor verdict (`PASS | ITERATE | TAKEOVER | ESCALATE`),
/// passed to `turn/start.outputSchema` so official Codex enforces strict JSON output natively.
pub fn supervisor_verdict_output_schema() -> Value {
    json!({
        "type": "object",
        "properties": {
            "verdict": {
                "type": "string",
                "enum": ["PASS", "ITERATE", "TAKEOVER", "ESCALATE"]
            },
            "summary": {
                "type": "string"
            },
            "feedback": {
                "type": ["string", "null"]
            }
        },
        "required": ["verdict", "summary", "feedback"],
        "additionalProperties": false
    })
}

/// Parses a Codex App Server `model/list` result into `(models, default_model_id)`.
pub fn parse_codex_app_server_models(result: &Value) -> (Vec<ModelOption>, Option<String>) {
    let mut models = Vec::new();
    let mut default_id: Option<String> = None;

    let Some(items) = result.get("data").and_then(|v| v.as_array()) else {
        return (models, default_id);
    };

    for item in items {
        if item.get("hidden").and_then(|v| v.as_bool()).unwrap_or(false) {
            continue;
        }
        let id = item
            .get("model")
            .or_else(|| item.get("id"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty());
        let Some(id) = id else { continue };

        let name = item
            .get("displayName")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();

        let is_default = item
            .get("isDefault")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        if is_default && default_id.is_none() {
            default_id = Some(id.to_string());
        }

        let default_reasoning_effort = item
            .get("defaultReasoningEffort")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        let supported_reasoning_efforts: Vec<String> = item
            .get("supportedReasoningEfforts")
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|opt| {
                        opt.get("reasoningEffort")
                            .or_else(|| opt.get("effort"))
                            .and_then(|v| v.as_str())
                            .or_else(|| opt.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(str::to_string)
                    })
                    .collect()
            })
            .unwrap_or_default();

        let effort_desc = default_reasoning_effort
            .as_deref()
            .map(|e| format!("默认推理强度: {}", e));

        models.push(ModelOption {
            id: id.to_string(),
            name,
            description: effort_desc,
            is_default,
            supported_reasoning_efforts,
            default_reasoning_effort,
        });
    }

    if default_id.is_none() {
        default_id = models.first().map(|m| m.id.clone());
    }

    (models, default_id)
}

/// Live-probes available models from an official local `codex app-server --stdio` instance.
pub fn probe_codex_app_server_models(
    exe_path: &str,
    working_dir: &Path,
    timeout_secs: u64,
) -> Result<(Vec<ModelOption>, Option<String>), String> {
    let (program, args) = build_codex_app_server_command(exe_path);
    let mut cmd = Command::new(&program);
    cmd.args(&args)
        .current_dir(working_dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("启动 codex app-server 失败: {}", e))?;
    let pid = child.id();
    let mut stdin = child
        .stdin
        .take()
        .ok_or_else(|| "无法打开 codex app-server stdin".to_string())?;
    let stdout = child
        .stdout
        .take()
        .ok_or_else(|| "无法打开 codex app-server stdout".to_string())?;

    let (tx, rx) = mpsc::channel::<Value>();
    thread::spawn(move || {
        let reader = BufReader::new(stdout);
        for line in reader.lines().map_while(Result::ok) {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                if tx.send(val).is_err() {
                    break;
                }
            }
        }
    });

    let write_msg = |stdin: &mut ChildStdin, payload: &Value| -> Result<(), String> {
        let raw = serde_json::to_string(payload).map_err(|e| e.to_string())?;
        stdin
            .write_all(raw.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("写入 codex app-server stdin 失败: {}", e))
    };

    let deadline = Instant::now() + Duration::from_secs(timeout_secs.max(5));

    let init_req = json!({
        "method": "initialize",
        "id": 1,
        "params": {
            "clientInfo": {
                "name": "megacook",
                "title": "MegaCook",
                "version": "0.1.0"
            }
        }
    });
    if let Err(e) = write_msg(&mut stdin, &init_req) {
        kill_process_tree(pid);
        let _ = child.wait();
        return Err(e);
    }

    let mut init_ok = false;
    while Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(rem.min(Duration::from_millis(250))) {
            Ok(msg) if msg.get("id").and_then(|v| v.as_i64()) == Some(1) => {
                if let Some(err) = msg.get("error") {
                    kill_process_tree(pid);
                    let _ = child.wait();
                    return Err(format!("initialize 错误: {}", err));
                }
                init_ok = true;
                break;
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    if !init_ok {
        kill_process_tree(pid);
        let _ = child.wait();
        return Err("codex app-server initialize 超时".into());
    }

    let _ = write_msg(
        &mut stdin,
        &json!({ "method": "initialized", "params": {} }),
    );

    let list_req = json!({
        "method": "model/list",
        "id": 2,
        "params": { "limit": 50, "includeHidden": false }
    });
    if let Err(e) = write_msg(&mut stdin, &list_req) {
        kill_process_tree(pid);
        let _ = child.wait();
        return Err(e);
    }

    let mut result = Err("model/list 超时".to_string());
    while Instant::now() < deadline {
        let rem = deadline.saturating_duration_since(Instant::now());
        match rx.recv_timeout(rem.min(Duration::from_millis(250))) {
            Ok(msg) if msg.get("id").and_then(|v| v.as_i64()) == Some(2) => {
                if let Some(res) = msg.get("result") {
                    result = Ok(parse_codex_app_server_models(res));
                } else if let Some(err) = msg.get("error") {
                    result = Err(format!("model/list 错误: {}", err));
                }
                break;
            }
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }

    drop(stdin);
    kill_process_tree(pid);
    let _ = child.wait();
    result
}

/// Evaluates an incoming `item/commandExecution/requestApproval` server request
/// against the shared deterministic safety guard.
pub fn evaluate_codex_command_approval(
    params: &Value,
    policy: &AcpPermissionPolicy,
) -> AcpPermissionDecision {
    let command_text = extract_command_text(params);
    let cwd = params
        .get("cwd")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let reason = params
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let actions_str = params
        .get("commandActions")
        .map(|v| v.to_string())
        .unwrap_or_default();

    let combined = format!("{}\n{}\n{}\n{}", command_text, cwd, reason, actions_str);

    // Inspect whether Codex explicitly classified every action as read-only (e.g. `read` / `listFiles` / `search`)
    let is_read_only_command = params
        .get("commandActions")
        .and_then(|v| v.as_array())
        .filter(|arr| !arr.is_empty())
        .is_some_and(|arr| {
            arr.iter().all(|a| {
                let kind = a
                    .get("type")
                    .and_then(|v| v.as_str())
                    .unwrap_or_default()
                    .to_ascii_lowercase();
                matches!(kind.as_str(), "read" | "listfiles" | "search")
            })
        });

    let mut target_paths = Vec::new();
    if !cwd.trim().is_empty() {
        target_paths.push(cwd.to_string());
    }
    if let Some(add) = params.get("additionalPermissions") {
        if let Some(fs) = add.get("fileSystem") {
            for key in ["write", "read"] {
                if let Some(arr) = fs.get(key).and_then(|v| v.as_array()) {
                    for p in arr {
                        if let Some(s) = p.as_str() {
                            target_paths.push(s.to_string());
                        }
                    }
                }
            }
        }
    }

    let label = truncate_label(
        if !command_text.trim().is_empty() {
            command_text.trim()
        } else if !reason.trim().is_empty() {
            reason.trim()
        } else {
            "commandExecution"
        },
        96,
    );

    evaluate_guard_rules(
        &label,
        &combined,
        &target_paths,
        is_read_only_command,
        !is_read_only_command,
        policy,
    )
}

/// Evaluates an incoming `item/fileChange/requestApproval` server request using the proposed
/// file paths recorded from `item/started` (`fileChange`) plus any `grantRoot` / `reason`.
pub fn evaluate_codex_file_change_approval(
    params: &Value,
    cached_paths: &[String],
    policy: &AcpPermissionPolicy,
) -> AcpPermissionDecision {
    let reason = params
        .get("reason")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let grant_root = params
        .get("grantRoot")
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    let mut target_paths: Vec<String> = cached_paths.to_vec();
    if !grant_root.trim().is_empty() {
        target_paths.push(grant_root.to_string());
    }

    let combined = format!("{}\n{}\n{}", reason, grant_root, target_paths.join("\n"));
    let label = if !target_paths.is_empty() {
        truncate_label(&format!("fileChange: {}", target_paths.join(", ")), 96)
    } else if !reason.trim().is_empty() {
        truncate_label(reason, 96)
    } else {
        "fileChange".to_string()
    };

    evaluate_guard_rules(&label, &combined, &target_paths, false, true, policy)
}

fn extract_command_text(params: &Value) -> String {
    if let Some(cmd) = params.get("command") {
        if let Some(s) = cmd.as_str() {
            return s.to_string();
        }
        if let Some(arr) = cmd.as_array() {
            let parts: Vec<&str> = arr.iter().filter_map(|v| v.as_str()).collect();
            if !parts.is_empty() {
                return parts.join(" ");
            }
        }
    }
    String::new()
}

fn truncate_label(s: &str, max_chars: usize) -> String {
    if s.chars().count() > max_chars {
        format!("{}…", s.chars().take(max_chars).collect::<String>())
    } else {
        s.to_string()
    }
}

fn now_epoch_ms_codex() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn extract_codex_error_info(err_obj: &Value) -> Option<String> {
    let raw = err_obj
        .get("codexErrorInfo")
        .or_else(|| err_obj.get("codex_error_info"))?;
    if let Some(s) = raw.as_str() {
        let trimmed = s.trim();
        if !trimmed.is_empty() {
            return Some(trimmed.to_string());
        }
    }
    if let Some(obj) = raw.as_object() {
        if let Some(t) = obj.get("type").and_then(|v| v.as_str()) {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
        if obj.len() == 1 {
            if let Some(k) = obj.keys().next() {
                let trimmed = k.trim();
                if !trimmed.is_empty() {
                    return Some(trimmed.to_string());
                }
            }
        }
    }
    None
}

fn is_codex_quota_error(codex_error_info: Option<&str>, message: &str) -> bool {
    if let Some(info) = codex_error_info {
        let info_lower = info.to_ascii_lowercase();
        if matches!(
            info_lower.as_str(),
            "usagelimitexceeded"
                | "usage_limit_exceeded"
                | "ratelimitexceeded"
                | "rate_limit_exceeded"
                | "quotaexceeded"
                | "quota_exceeded"
        ) || info_lower.contains("usagelimit")
            || info_lower.contains("ratelimit")
            || info_lower.contains("usage_limit")
            || info_lower.contains("rate_limit")
        {
            return true;
        }
    }
    let msg_lower = message.to_ascii_lowercase();
    const MSG_SIGNALS: &[&str] = &[
        "usage limit",
        "rate limit",
        "rate_limit",
        "too many requests",
        "hit your limit",
        "quota exceeded",
        "429",
    ];
    MSG_SIGNALS.iter().any(|s| msg_lower.contains(s))
}

#[derive(Debug, Clone)]
struct ParsedRateLimitWindow {
    window_kind: &'static str,
    used_percent: Option<f64>,
    window_duration_mins: Option<u64>,
    reset_at_ms: u64,
}

fn extract_codex_quota_hint_from_snapshot(
    snapshot: &Value,
    now_epoch_ms: u64,
    confirmed_quota_error: bool,
    source_prefix: &str,
) -> StructuredQuotaHint {
    let mut containers: Vec<&Value> = Vec::new();
    if let Some(rl) = snapshot
        .get("rateLimits")
        .or_else(|| snapshot.get("rate_limits"))
    {
        containers.push(rl);
    }
    if let Some(by_id) = snapshot
        .get("rateLimitsByLimitId")
        .or_else(|| snapshot.get("rate_limits_by_limit_id"))
        .and_then(|v| v.as_object())
    {
        if let Some(codex_bucket) = by_id.get("codex") {
            containers.push(codex_bucket);
        }
        for (k, v) in by_id {
            if k != "codex" {
                containers.push(v);
            }
        }
    }
    if snapshot.get("primary").is_some() || snapshot.get("secondary").is_some() {
        containers.push(snapshot);
    }

    let mut windows: Vec<ParsedRateLimitWindow> = Vec::new();
    for container in containers {
        for kind in ["primary", "secondary"] {
            let Some(w) = container.get(kind).and_then(|v| v.as_object()) else {
                continue;
            };
            let resets_at_raw = w
                .get("resetsAt")
                .or_else(|| w.get("resets_at"))
                .and_then(|v| v.as_u64().or_else(|| v.as_i64().filter(|&n| n > 0).map(|n| n as u64)));
            let Some(raw_ts) = resets_at_raw else {
                continue;
            };
            let reset_at_ms = if raw_ts < 100_000_000_000 {
                raw_ts.saturating_mul(1000)
            } else {
                raw_ts
            };
            if reset_at_ms <= now_epoch_ms {
                continue;
            }
            let used_percent = w
                .get("usedPercent")
                .or_else(|| w.get("used_percent"))
                .and_then(|v| v.as_f64());
            let window_duration_mins = w
                .get("windowDurationMins")
                .or_else(|| w.get("window_duration_mins"))
                .and_then(|v| v.as_u64());

            let dup = windows.iter().any(|existing| {
                existing.reset_at_ms == reset_at_ms
                    && existing.window_duration_mins == window_duration_mins
            });
            if !dup {
                windows.push(ParsedRateLimitWindow {
                    window_kind: kind,
                    used_percent,
                    window_duration_mins,
                    reset_at_ms,
                });
            }
        }
    }

    let exhausted: Vec<&ParsedRateLimitWindow> = windows
        .iter()
        .filter(|w| w.used_percent.is_some_and(|p| p >= 99.0))
        .collect();
    let selected: Option<&ParsedRateLimitWindow> = if !exhausted.is_empty() {
        exhausted.into_iter().max_by_key(|w| w.reset_at_ms)
    } else {
        windows
            .iter()
            .filter(|w| w.used_percent.is_some_and(|p| p >= 90.0))
            .max_by(|a, b| {
                let pa = a.used_percent.unwrap_or(0.0);
                let pb = b.used_percent.unwrap_or(0.0);
                pa.partial_cmp(&pb)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.reset_at_ms.cmp(&b.reset_at_ms))
            })
    };

    let Some(win) = selected else {
        return StructuredQuotaHint {
            reset_at_ms: None,
            is_weekly_cap: false,
            source: source_prefix.to_string(),
            confirmed_quota_error,
        };
    };

    let is_weekly_cap = win.window_duration_mins.is_some_and(|m| m >= 1440)
        || (win.window_duration_mins.is_none()
            && win.window_kind == "secondary"
            && win.reset_at_ms.saturating_sub(now_epoch_ms) > 6 * 3600 * 1000);
    let mins_label = match win.window_duration_mins {
        Some(m) if m >= 1440 && m % 1440 == 0 => format!("{}d", m / 1440),
        Some(m) if m >= 60 && m % 60 == 0 => format!("{}h", m / 60),
        Some(m) => format!("{}m", m),
        None => win.window_kind.to_string(),
    };
    let pct_round = win.used_percent.unwrap_or(0.0).round() as u64;
    let source = format!("{} ({}窗口, {}% 已用)", source_prefix, mins_label, pct_round);

    StructuredQuotaHint {
        reset_at_ms: Some(win.reset_at_ms),
        is_weekly_cap,
        source,
        confirmed_quota_error,
    }
}

/// Persistent bidirectional client for OpenAI's official `codex app-server --stdio`.
pub struct CodexAppServerClient {
    child: Child,
    pid: u32,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    rx: mpsc::Receiver<IncomingRpc>,
    next_id: AtomicI64,
    pub thread_id: String,
    pub session_id: String,
    pub resumed: bool,
    desired_model: String,
    turn_options: CodexTurnOptions,
    working_dir: std::path::PathBuf,
    last_rate_limits: Option<Value>,
    closed: bool,
}

impl CodexAppServerClient {
    pub fn connect(
        spec: &CodexAppServerLaunchSpec,
        working_dir: &Path,
        desired_model: &str,
        readonly_mode: bool,
        resume_thread_id: Option<&str>,
        pid_slot: &Arc<Mutex<Option<u32>>>,
    ) -> Result<Self, String> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());

        #[cfg(target_os = "windows")]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("无法启动 codex app-server ({}): {}", spec.program, e))?;
        let pid = child.id();
        if let Ok(mut g) = pid_slot.lock() {
            *g = Some(pid);
        }

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "无法打开 codex app-server stdin".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "无法打开 codex app-server stdout".to_string())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "无法打开 codex app-server stderr".to_string())?;

        let (tx, rx) = mpsc::channel::<IncomingRpc>();
        let tx_out = tx.clone();
        thread::spawn(move || {
            let reader = BufReader::new(stdout);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if trimmed.is_empty() {
                    continue;
                }
                if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
                    if tx_out.send(IncomingRpc::Message(val)).is_err() {
                        break;
                    }
                }
            }
            let _ = tx_out.send(IncomingRpc::Eof);
        });

        let tx_err = tx;
        thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                let trimmed = line.trim();
                if !trimmed.is_empty() {
                    if tx_err.send(IncomingRpc::StderrLine(trimmed.to_string())).is_err() {
                        break;
                    }
                }
            }
        });

        let mut client = Self {
            child,
            pid,
            stdin: Arc::new(Mutex::new(Some(stdin))),
            rx,
            next_id: AtomicI64::new(1),
            thread_id: String::new(),
            session_id: String::new(),
            resumed: false,
            desired_model: desired_model.trim().to_string(),
            turn_options: spec.turn_options.clone(),
            working_dir: working_dir.to_path_buf(),
            last_rate_limits: None,
            closed: false,
        };

        // 1. Official handshake: `initialize` -> `initialized`
        let init_params = json!({
            "clientInfo": {
                "name": "megacook",
                "title": "MegaCook",
                "version": "0.1.0"
            }
        });
        client
            .send_request_and_wait("initialize", init_params, Duration::from_secs(20))
            .map_err(|e| {
                client.close(pid_slot);
                format!("codex app-server initialize 失败: {}", e)
            })?;

        client
            .send_notification("initialized", json!({}))
            .map_err(|e| {
                client.close(pid_slot);
                format!("发送 initialized 通知失败: {}", e)
            })?;

        // 2. Open thread: `thread/resume` (if resuming non-readonly) -> fallback `thread/start`
        let mut resumed = false;
        let mut thread_obj: Option<Value> = None;

        if !readonly_mode {
            if let Some(tid) = resume_thread_id.map(str::trim).filter(|s| !s.is_empty()) {
                let resume_params = json!({
                    "threadId": tid,
                    "excludeTurns": true
                });
                if let Ok(res) = client.send_request_and_wait(
                    "thread/resume",
                    resume_params,
                    Duration::from_secs(20),
                ) {
                    if let Some(t) = res.get("thread") {
                        thread_obj = Some(t.clone());
                        resumed = true;
                    }
                }
            }
        }

        if thread_obj.is_none() {
            let mut start_params = json!({
                "cwd": working_dir.to_string_lossy().to_string(),
                "approvalPolicy": "on-request",
                "sandbox": if readonly_mode { "read-only" } else { "workspace-write" },
                "ephemeral": readonly_mode,
                "serviceName": "megacook"
            });
            if !client.desired_model.is_empty() {
                start_params["model"] = json!(client.desired_model);
            }
            let res = client
                .send_request_and_wait("thread/start", start_params, Duration::from_secs(20))
                .map_err(|e| {
                    client.close(pid_slot);
                    format!("codex app-server thread/start 失败: {}", e)
                })?;
            thread_obj = res.get("thread").cloned();
        }

        let t = thread_obj.ok_or_else(|| {
            client.close(pid_slot);
            "codex app-server 未返回 thread 对象".to_string()
        })?;

        let thread_id = t
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .ok_or_else(|| {
                client.close(pid_slot);
                "codex app-server 未返回 thread.id".to_string()
            })?
            .to_string();

        let session_id = t
            .get("sessionId")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(&thread_id)
            .to_string();

        client.thread_id = thread_id;
        client.session_id = session_id;
        client.resumed = resumed;

        Ok(client)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    fn alloc_id(&self) -> i64 {
        self.next_id.fetch_add(1, Ordering::SeqCst)
    }

    fn write_json(&self, payload: &Value) -> Result<(), String> {
        let raw = serde_json::to_string(payload).map_err(|e| e.to_string())?;
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| "codex app-server stdin 锁异常".to_string())?;
        let Some(stdin) = guard.as_mut() else {
            return Err("codex app-server stdin 已关闭".into());
        };
        stdin
            .write_all(raw.as_bytes())
            .and_then(|_| stdin.write_all(b"\n"))
            .and_then(|_| stdin.flush())
            .map_err(|e| format!("写入 codex app-server stdin 失败: {}", e))
    }

    fn send_notification(&self, method: &str, params: Value) -> Result<(), String> {
        self.write_json(&json!({
            "method": method,
            "params": params
        }))
    }

    fn send_response(&self, id: Value, result: Value) -> Result<(), String> {
        self.write_json(&json!({
            "id": id,
            "result": result
        }))
    }

    fn send_request_and_wait(
        &self,
        method: &str,
        params: Value,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.alloc_id();
        self.write_json(&json!({
            "method": method,
            "id": id,
            "params": params
        }))?;
        self.wait_for_response(id, method, timeout)
    }

    fn send_request_no_params_and_wait(
        &self,
        method: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        let id = self.alloc_id();
        self.write_json(&json!({
            "method": method,
            "id": id
        }))?;
        self.wait_for_response(id, method, timeout)
    }

    fn wait_for_response(
        &self,
        id: i64,
        method: &str,
        timeout: Duration,
    ) -> Result<Value, String> {
        let deadline = Instant::now() + timeout;
        while Instant::now() < deadline {
            let rem = deadline.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(rem.min(Duration::from_millis(200))) {
                Ok(IncomingRpc::Message(msg)) => {
                    if msg.get("id").and_then(|v| v.as_i64()) == Some(id) {
                        if let Some(err) = msg.get("error") {
                            let emsg = err
                                .get("message")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| err.to_string());
                            return Err(emsg);
                        }
                        return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
                    }
                }
                Ok(IncomingRpc::StderrLine(_)) => {}
                Ok(IncomingRpc::Eof) => {
                    return Err("codex app-server 进程提前退出".into());
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err("codex app-server 输出通道断开".into());
                }
            }
        }
        Err(format!("等待 {} 响应超时", method))
    }

    fn read_rate_limits_snapshot(&mut self, timeout: Duration) -> Result<Value, String> {
        let res = match self.send_request_and_wait("account/rateLimits/read", json!({}), timeout) {
            Ok(v) => Ok(v),
            Err(err) => {
                let lower = err.to_ascii_lowercase();
                if lower.contains("invalid params")
                    || lower.contains("expected null")
                    || lower.contains("expected unit")
                {
                    self.send_request_no_params_and_wait("account/rateLimits/read", timeout)
                } else {
                    Err(err)
                }
            }
        };
        if let Ok(ref val) = res {
            self.last_rate_limits = Some(val.clone());
        }
        res
    }

    fn build_quota_hint_on_failure<F>(
        &mut self,
        codex_error_info: Option<&str>,
        emsg: &str,
        on_log: &mut F,
    ) -> Option<StructuredQuotaHint>
    where
        F: FnMut(&str, String),
    {
        if !is_codex_quota_error(codex_error_info, emsg) {
            return None;
        }
        let confirmed = codex_error_info.is_some_and(|info| is_codex_quota_error(Some(info), ""));
        let now_ms = now_epoch_ms_codex();
        let hint = match self.read_rate_limits_snapshot(Duration::from_secs(4)) {
            Ok(snap) => extract_codex_quota_hint_from_snapshot(
                &snap,
                now_ms,
                confirmed,
                "Codex account/rateLimits/read",
            ),
            Err(_) => {
                if let Some(ref cached) = self.last_rate_limits {
                    extract_codex_quota_hint_from_snapshot(
                        cached,
                        now_ms,
                        confirmed,
                        "Codex account/rateLimits/updated 缓存",
                    )
                } else {
                    StructuredQuotaHint {
                        reset_at_ms: None,
                        is_weekly_cap: false,
                        source: codex_error_info.unwrap_or("Codex 限流").to_string(),
                        confirmed_quota_error: confirmed,
                    }
                }
            }
        };
        if hint.reset_at_ms.is_some() {
            on_log(
                "system",
                format!("ℹ 已通过 {} 获取精确重置时间戳", hint.source),
            );
        }
        Some(hint)
    }

    fn send_interrupt(&self, turn_id: &str) {
        if turn_id.trim().is_empty() {
            return;
        }
        let id = self.alloc_id();
        let _ = self.write_json(&json!({
            "method": "turn/interrupt",
            "id": id,
            "params": {
                "threadId": self.thread_id,
                "turnId": turn_id
            }
        }));
    }

    /// Runs one prompt turn on the persistent Codex thread with:
    /// - Real-time `item/*/requestApproval` policy enforcement
    /// - Native in-flight `turn/steer` (no interruption needed!)
    /// - Native `turn/interrupt` on cancel or `AnomalyTracker` trip
    /// - Optional `output_schema` (enforced by Codex for Supervisor verdicts)
    pub fn run_turn<F>(
        &mut self,
        prompt: &str,
        image_paths: &[String],
        output_schema: Option<&Value>,
        policy: &AcpPermissionPolicy,
        cancel_flag: &Arc<AtomicBool>,
        steer_rx: Option<&mpsc::Receiver<SteerPayload>>,
        on_log: &mut F,
    ) -> AcpTurnResult
    where
        F: FnMut(&str, String),
    {
        let sandbox_policy = if policy.readonly_mode {
            json!({
                "type": "readOnly",
                "access": { "type": "fullAccess" }
            })
        } else {
            json!({
                "type": "workspaceWrite",
                "writableRoots": [policy.workspace_root.to_string_lossy().to_string()],
                "networkAccess": false
            })
        };

        let mut input_items = vec![json!({ "type": "text", "text": prompt })];
        for img_path in image_paths {
            if !img_path.trim().is_empty() {
                input_items.push(json!({ "type": "localImage", "path": img_path }));
            }
        }

        let mut start_params = json!({
            "threadId": self.thread_id,
            "input": input_items,
            "cwd": self.working_dir.to_string_lossy().to_string(),
            "approvalPolicy": "on-request",
            "sandboxPolicy": sandbox_policy
        });
        if !self.desired_model.is_empty() {
            start_params["model"] = json!(self.desired_model);
        }
        self.turn_options.apply(&mut start_params);
        if let Some(schema) = output_schema {
            start_params["outputSchema"] = schema.clone();
        }

        let start_id = self.alloc_id();
        if let Err(e) = self.write_json(&json!({
            "method": "turn/start",
            "id": start_id,
            "params": start_params
        })) {
            return AcpTurnResult {
                stop_kind: AcpTurnStopKind::Failed(e),
                stdout_lines: Vec::new(),
                denied_permissions: 0,
                steer_message: None,
                quota_hint: None,
            };
        }

        let mut active_turn_id: Option<String> = None;
        let mut stdout_lines: Vec<String> = Vec::new();
        let mut delta_buf = String::new();
        let mut streamed_agent_text = false;
        let mut file_change_paths_by_item: HashMap<String, Vec<String>> = HashMap::new();
        let mut anomaly = AnomalyTracker::default();
        let mut denied_permissions: u32 = 0;
        let mut last_codex_error_info: Option<String> = None;

        let mut interrupt_sent = false;
        let mut interrupt_reason: Option<String> = None;
        let mut interrupt_deadline: Option<Instant> = None;

        let flush_delta = |buf: &mut String, out: &mut Vec<String>, log: &mut F| {
            let trimmed = buf.trim_end_matches(&['\r', '\n'][..]);
            if !trimmed.is_empty() {
                for line in trimmed.split('\n') {
                    let clean = line.trim_end_matches('\r');
                    out.push(clean.to_string());
                    log("stdout", clean.to_string());
                }
            }
            buf.clear();
        };

        loop {
            // 1. Check external cancellation flag -> native `turn/interrupt`
            if !interrupt_sent && cancel_flag.load(Ordering::SeqCst) {
                interrupt_sent = true;
                interrupt_deadline = Some(Instant::now() + Duration::from_millis(2500));
                if let Some(ref tid) = active_turn_id {
                    on_log("system", "⏹ 收到停止信号，正在发送 Codex turn/interrupt 优雅中断…".into());
                    self.send_interrupt(tid);
                } else {
                    flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                    return AcpTurnResult {
                        stop_kind: AcpTurnStopKind::Cancelled,
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
            }

            // 2. Check live human mid-turn steer -> native `turn/steer` (NO cancel!)
            if !interrupt_sent {
                if let Some(rx) = steer_rx {
                    if let Ok(payload) = rx.try_recv() {
                        let trimmed = payload.message.trim().to_string();
                        let has_images = !payload.image_paths.is_empty();
                        if !trimmed.is_empty() || has_images {
                            if let Some(ref tid) = active_turn_id {
                                flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                                let img_suffix = if has_images {
                                    format!(" (+{} 张图片)", payload.image_paths.len())
                                } else {
                                    String::new()
                                };
                                on_log(
                                    "system",
                                    format!(
                                        "⚡ [Codex 原生 Steer · 零打断注入当前回合] {}{}",
                                        truncate_label(&trimmed, 120),
                                        img_suffix
                                    ),
                                );
                                let mut steer_input = Vec::new();
                                if !trimmed.is_empty() {
                                    steer_input.push(json!({ "type": "text", "text": trimmed }));
                                } else {
                                    steer_input.push(json!({ "type": "text", "text": "请查看附带的图片并继续处理。" }));
                                }
                                for img_path in &payload.image_paths {
                                    if !img_path.trim().is_empty() {
                                        steer_input.push(json!({ "type": "localImage", "path": img_path }));
                                    }
                                }
                                let steer_id = self.alloc_id();
                                let _ = self.write_json(&json!({
                                    "method": "turn/steer",
                                    "id": steer_id,
                                    "params": {
                                        "threadId": self.thread_id,
                                        "input": steer_input,
                                        "expectedTurnId": tid
                                    }
                                }));
                            }
                        }
                    }
                }
            }

            // 3. Enforce graceful interrupt deadline
            if let Some(deadline) = interrupt_deadline {
                if Instant::now() >= deadline {
                    flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                    let stop_kind = if let Some(reason) = interrupt_reason {
                        AcpTurnStopKind::GuardInterrupted(reason)
                    } else {
                        AcpTurnStopKind::Cancelled
                    };
                    return AcpTurnResult {
                        stop_kind,
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
            }

            match self.rx.recv_timeout(Duration::from_millis(80)) {
                Ok(IncomingRpc::StderrLine(line)) => {
                    on_log("stderr", line);
                }
                Ok(IncomingRpc::Eof) => {
                    flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                    let stop_kind = if cancel_flag.load(Ordering::SeqCst) {
                        AcpTurnStopKind::Cancelled
                    } else if let Some(reason) = interrupt_reason {
                        AcpTurnStopKind::GuardInterrupted(reason)
                    } else {
                        AcpTurnStopKind::Failed("codex app-server 进程意外退出".into())
                    };
                    return AcpTurnResult {
                        stop_kind,
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
                Ok(IncomingRpc::Message(msg)) => {
                    // Response to our `turn/start` request
                    if msg.get("id").and_then(|v| v.as_i64()) == Some(start_id) {
                        if let Some(err) = msg.get("error") {
                            let emsg = err
                                .get("message")
                                .and_then(|v| v.as_str())
                                .map(str::to_string)
                                .unwrap_or_else(|| err.to_string());
                            let err_info = extract_codex_error_info(err)
                                .or_else(|| last_codex_error_info.clone());
                            flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                            let quota_hint = self.build_quota_hint_on_failure(
                                err_info.as_deref(),
                                &emsg,
                                on_log,
                            );
                            return AcpTurnResult {
                                stop_kind: AcpTurnStopKind::Failed(format!("turn/start 失败: {}", emsg)),
                                stdout_lines,
                                denied_permissions,
                                steer_message: None,
                                quota_hint,
                            };
                        }
                        if let Some(tid) = msg
                            .get("result")
                            .and_then(|r| r.get("turn"))
                            .and_then(|t| t.get("id"))
                            .and_then(|v| v.as_str())
                        {
                            active_turn_id = Some(tid.to_string());
                        }
                        continue;
                    }

                    let method = msg.get("method").and_then(|v| v.as_str()).unwrap_or_default();
                    let params = msg.get("params").cloned().unwrap_or(Value::Null);

                    // Server-initiated RPC requests (have both `id` and `method`)
                    if let Some(req_id) = msg.get("id").cloned() {
                        match method {
                            "item/commandExecution/requestApproval" => {
                                let decision = evaluate_codex_command_approval(&params, policy);
                                match decision {
                                    AcpPermissionDecision::Allow { reason } => {
                                        anomaly.record_permission_allow();
                                        on_log(
                                            "system",
                                            format!("✓ [Codex 审批放行] {}", reason),
                                        );
                                        let _ = self.send_response(req_id, json!({ "decision": "accept" }));
                                    }
                                    AcpPermissionDecision::Deny { reason } => {
                                        denied_permissions += 1;
                                        on_log(
                                            "system",
                                            format!("🛡 [Codex 护栏拦截] {}", reason),
                                        );
                                        if let Some(trip_reason) = anomaly.record_permission_denial(&reason) {
                                            let _ = self.send_response(req_id, json!({ "decision": "cancel" }));
                                            if !interrupt_sent {
                                                interrupt_sent = true;
                                                interrupt_reason = Some(trip_reason.clone());
                                                interrupt_deadline = Some(Instant::now() + Duration::from_millis(2500));
                                                on_log("system", format!("🚨 [异常熔断] {}", trip_reason));
                                                if let Some(ref tid) = active_turn_id {
                                                    self.send_interrupt(tid);
                                                }
                                            }
                                        } else {
                                            let _ = self.send_response(req_id, json!({ "decision": "decline" }));
                                        }
                                    }
                                }
                            }
                            "item/fileChange/requestApproval" => {
                                let item_id = params
                                    .get("itemId")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or_default();
                                let cached = file_change_paths_by_item
                                    .get(item_id)
                                    .map(|v| v.as_slice())
                                    .unwrap_or(&[]);
                                let decision = evaluate_codex_file_change_approval(&params, cached, policy);
                                match decision {
                                    AcpPermissionDecision::Allow { reason } => {
                                        anomaly.record_permission_allow();
                                        on_log(
                                            "system",
                                            format!("✓ [Codex 文件修改放行] {}", reason),
                                        );
                                        let _ = self.send_response(req_id, json!({ "decision": "accept" }));
                                    }
                                    AcpPermissionDecision::Deny { reason } => {
                                        denied_permissions += 1;
                                        on_log(
                                            "system",
                                            format!("🛡 [Codex 文件修改拦截] {}", reason),
                                        );
                                        if let Some(trip_reason) = anomaly.record_permission_denial(&reason) {
                                            let _ = self.send_response(req_id, json!({ "decision": "cancel" }));
                                            if !interrupt_sent {
                                                interrupt_sent = true;
                                                interrupt_reason = Some(trip_reason.clone());
                                                interrupt_deadline = Some(Instant::now() + Duration::from_millis(2500));
                                                on_log("system", format!("🚨 [异常熔断] {}", trip_reason));
                                                if let Some(ref tid) = active_turn_id {
                                                    self.send_interrupt(tid);
                                                }
                                            }
                                        } else {
                                            let _ = self.send_response(req_id, json!({ "decision": "decline" }));
                                        }
                                    }
                                }
                            }
                            "item/permissions/requestApproval" => {
                                // Keep sandbox tight: deny extra out-of-sandbox permissions cleanly
                                denied_permissions += 1;
                                on_log(
                                    "system",
                                    "🛡 [Codex 沙箱守卫] 已拒绝额外的沙箱外权限扩张请求".into(),
                                );
                                let _ = self.send_response(req_id, json!({ "permissions": {} }));
                            }
                            "mcpServer/elicitation/request" => {
                                let _ = self.send_response(
                                    req_id,
                                    json!({ "action": "decline", "content": Value::Null }),
                                );
                            }
                            _ => {
                                // Unknown server request — respond with empty object to avoid hanging
                                let _ = self.send_response(req_id, json!({}));
                            }
                        }
                        continue;
                    }

                    // Server notifications
                    match method {
                        "turn/started" => {
                            if let Some(tid) = params
                                .get("turn")
                                .and_then(|t| t.get("id"))
                                .and_then(|v| v.as_str())
                            {
                                active_turn_id = Some(tid.to_string());
                            }
                        }
                        "item/agentMessage/delta" => {
                            if let Some(delta) = params.get("delta").and_then(|v| v.as_str()) {
                                streamed_agent_text = true;
                                delta_buf.push_str(delta);
                                while let Some(pos) = delta_buf.find('\n') {
                                    let line = delta_buf[..pos].trim_end_matches('\r').to_string();
                                    delta_buf.drain(..=pos);
                                    stdout_lines.push(line.clone());
                                    on_log("stdout", line);
                                }
                            }
                        }
                        "item/started" => {
                            if let Some(item) = params.get("item") {
                                let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                                let item_id = item.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                                match item_type {
                                    "commandExecution" => {
                                        let cmd = extract_command_text(item);
                                        if !cmd.trim().is_empty() {
                                            flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                                            on_log(
                                                "system",
                                                format!("▸ [命令] {}", truncate_label(cmd.trim(), 120)),
                                            );
                                        }
                                    }
                                    "fileChange" => {
                                        let mut paths = Vec::new();
                                        if let Some(changes) = item.get("changes").and_then(|v| v.as_array()) {
                                            for ch in changes {
                                                if let Some(p) = ch.get("path").and_then(|v| v.as_str()) {
                                                    paths.push(p.to_string());
                                                }
                                            }
                                        }
                                        if !item_id.is_empty() && !paths.is_empty() {
                                            file_change_paths_by_item.insert(item_id.to_string(), paths.clone());
                                        }
                                        if !paths.is_empty() {
                                            flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                                            on_log(
                                                "system",
                                                format!(
                                                    "▸ [文件修改] {}",
                                                    truncate_label(&paths.join(", "), 120)
                                                ),
                                            );
                                        }
                                    }
                                    "mcpToolCall" => {
                                        let server = item.get("server").and_then(|v| v.as_str()).unwrap_or("");
                                        let tool = item.get("tool").and_then(|v| v.as_str()).unwrap_or("");
                                        if !tool.is_empty() {
                                            flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                                            on_log("system", format!("▸ [MCP] {}/{}", server, tool));
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "item/completed" => {
                            if let Some(item) = params.get("item") {
                                let item_type = item.get("type").and_then(|v| v.as_str()).unwrap_or_default();
                                let item_id = item.get("id").and_then(|v| v.as_str()).unwrap_or_default();
                                let status = item.get("status").and_then(|v| v.as_str()).unwrap_or_default();

                                match item_type {
                                    "agentMessage" => {
                                        flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                                        if !streamed_agent_text {
                                            if let Some(text) = item.get("text").and_then(|v| v.as_str()) {
                                                for line in text.lines() {
                                                    stdout_lines.push(line.to_string());
                                                    on_log("stdout", line.to_string());
                                                }
                                            }
                                        }
                                        streamed_agent_text = false;
                                    }
                                    "commandExecution" | "fileChange" | "mcpToolCall" => {
                                        let normalized_status = match status {
                                            "failed" | "declined" => "failed",
                                            "completed" => "completed",
                                            other => other,
                                        };
                                        if let Some(trip_reason) =
                                            anomaly.record_tool_status(item_id, normalized_status)
                                        {
                                            if !interrupt_sent {
                                                interrupt_sent = true;
                                                interrupt_reason = Some(trip_reason.clone());
                                                interrupt_deadline = Some(
                                                    Instant::now() + Duration::from_millis(2500),
                                                );
                                                on_log(
                                                    "system",
                                                    format!("🚨 [异常熔断] {}", trip_reason),
                                                );
                                                if let Some(ref tid) = active_turn_id {
                                                    self.send_interrupt(tid);
                                                }
                                            }
                                        }
                                    }
                                    _ => {}
                                }
                            }
                        }
                        "turn/plan/updated" => {
                            if let Some(plan) = params.get("plan").and_then(|v| v.as_array()) {
                                let steps: Vec<String> = plan
                                    .iter()
                                    .filter_map(|p| {
                                        let step = p.get("step").and_then(|v| v.as_str())?;
                                        let st = p.get("status").and_then(|v| v.as_str()).unwrap_or("");
                                        Some(format!("[{}] {}", st, step))
                                    })
                                    .take(4)
                                    .collect();
                                if !steps.is_empty() {
                                    on_log("system", format!("📋 计划更新: {}", steps.join(" → ")));
                                }
                            }
                        }
                        "account/rateLimits/updated" => {
                            self.last_rate_limits = Some(params.clone());
                        }
                        "error" => {
                            let will_retry = params
                                .get("willRetry")
                                .and_then(|v| v.as_bool())
                                .unwrap_or(false);
                            if let Some(info) = params.get("error").and_then(extract_codex_error_info) {
                                last_codex_error_info = Some(info);
                            }
                            let emsg = params
                                .get("error")
                                .and_then(|e| e.get("message"))
                                .and_then(|v| v.as_str())
                                .unwrap_or("未知错误");
                            if !will_retry {
                                on_log("stderr", format!("✖ Codex 错误: {}", emsg));
                            }
                        }
                        "turn/completed" => {
                            flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                            let turn = params.get("turn").unwrap_or(&Value::Null);
                            let status = turn
                                .get("status")
                                .and_then(|v| v.as_str())
                                .unwrap_or("completed");
                            let mut quota_hint: Option<StructuredQuotaHint> = None;
                            let stop_kind = if let Some(reason) = interrupt_reason {
                                AcpTurnStopKind::GuardInterrupted(reason)
                            } else if cancel_flag.load(Ordering::SeqCst) || status == "interrupted" {
                                AcpTurnStopKind::Cancelled
                            } else if status == "failed" {
                                let emsg = turn
                                    .get("error")
                                    .and_then(|e| e.get("message"))
                                    .and_then(|v| v.as_str())
                                    .unwrap_or("Codex Turn 执行失败");
                                let err_info = turn
                                    .get("error")
                                    .and_then(extract_codex_error_info)
                                    .or_else(|| last_codex_error_info.clone());
                                quota_hint = self.build_quota_hint_on_failure(
                                    err_info.as_deref(),
                                    emsg,
                                    on_log,
                                );
                                AcpTurnStopKind::Failed(emsg.to_string())
                            } else {
                                AcpTurnStopKind::EndTurn
                            };
                            return AcpTurnResult {
                                stop_kind,
                                stdout_lines,
                                denied_permissions,
                                steer_message: None,
                                quota_hint,
                            };
                        }
                        _ => {}
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    flush_delta(&mut delta_buf, &mut stdout_lines, on_log);
                    return AcpTurnResult {
                        stop_kind: AcpTurnStopKind::Failed("codex app-server 连接意外断开".into()),
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
            }
        }
    }

    pub fn close(&mut self, pid_slot: &Arc<Mutex<Option<u32>>>) {
        if self.closed {
            return;
        }
        self.closed = true;
        if let Ok(mut g) = self.stdin.lock() {
            *g = None;
        }
        if let Ok(mut g) = pid_slot.lock() {
            if *g == Some(self.pid) {
                *g = None;
            }
        }
        kill_process_tree(self.pid);
        let _ = self.child.wait();
    }
}

impl Drop for CodexAppServerClient {
    fn drop(&mut self) {
        if !self.closed {
            self.closed = true;
            if let Ok(mut g) = self.stdin.lock() {
                *g = None;
            }
            kill_process_tree(self.pid);
            let _ = self.child.wait();
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CodexCloudEnvironment {
    pub id: String,
    pub name: String,
    pub is_owner: bool,
    pub is_default: bool,
    pub repositories: Vec<String>,
}

fn codex_home_dir() -> Option<PathBuf> {
    if let Ok(explicit) = std::env::var("CODEX_HOME") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    let home = std::env::var("USERPROFILE")
        .or_else(|_| std::env::var("HOME"))
        .ok()?;
    let trimmed = home.trim();
    if trimmed.is_empty() {
        return None;
    }
    Some(PathBuf::from(trimmed).join(".codex"))
}

/// Decodes a SQLite big-endian 1..=9 byte varint.
fn read_sqlite_varint(buf: &[u8], offset: usize) -> Option<(u64, usize)> {
    let mut value: u64 = 0;
    for i in 0..9 {
        let b = *buf.get(offset + i)?;
        if i == 8 {
            value = (value << 8) | (b as u64);
            return Some((value, offset + 9));
        }
        value = (value << 7) | ((b & 0x7F) as u64);
        if (b & 0x80) == 0 {
            return Some((value, offset + i + 1));
        }
    }
    None
}

fn sqlite_serial_type_len(serial: u64) -> Option<usize> {
    match serial {
        0 => Some(0),
        1 => Some(1),
        2 => Some(2),
        3 => Some(3),
        4 => Some(4),
        5 => Some(6),
        6 | 7 => Some(8),
        8 | 9 => Some(0),
        10 | 11 => None,
        n if n >= 12 => Some(((n - 12) / 2) as usize),
        _ => None,
    }
}

/// Pure-Rust read-only SQLite 3 table-leaf + overflow-page + WAL-overlay scanner
/// that extracts `(key, value)` text pairs from Codex App's `settings(scope, key, value)` table.
fn extract_codex_sqlite_settings(
    db_bytes: &[u8],
    wal_bytes: Option<&[u8]>,
    key_matcher: impl Fn(&str) -> bool,
) -> Vec<(String, String)> {
    if db_bytes.len() < 100 || &db_bytes[0..16] != b"SQLite format 3\0" {
        return Vec::new();
    }
    let raw_page_size = u16::from_be_bytes([db_bytes[16], db_bytes[17]]) as usize;
    let page_size = if raw_page_size == 1 {
        65536
    } else if raw_page_size >= 512 && raw_page_size.is_power_of_two() {
        raw_page_size
    } else {
        return Vec::new();
    };
    let reserved = db_bytes[20] as usize;
    if reserved >= page_size || page_size - reserved <= 35 {
        return Vec::new();
    }
    let usable_size = page_size - reserved;

    let mut pages: HashMap<u32, &[u8]> = HashMap::new();
    let total_pages = db_bytes.len() / page_size;
    for idx in 0..total_pages {
        let start = idx * page_size;
        pages.insert((idx + 1) as u32, &db_bytes[start..start + page_size]);
    }

    // Apply WAL frames on top (latest valid frame wins per page_no) so live Codex App updates show up.
    if let Some(wal) = wal_bytes {
        if wal.len() >= 32 {
            let wal_magic = u32::from_be_bytes([wal[0], wal[1], wal[2], wal[3]]);
            let wal_page_size = u32::from_be_bytes([wal[8], wal[9], wal[10], wal[11]]) as usize;
            if (wal_magic == 0x377F_0682 || wal_magic == 0x377F_0683) && wal_page_size == page_size {
                let wal_salt1 = &wal[16..20];
                let wal_salt2 = &wal[20..24];
                let frame_stride = 24 + page_size;
                let mut pos = 32;
                while pos + frame_stride <= wal.len() {
                    let frame_salt1 = &wal[pos + 8..pos + 12];
                    let frame_salt2 = &wal[pos + 12..pos + 16];
                    if frame_salt1 != wal_salt1 || frame_salt2 != wal_salt2 {
                        break;
                    }
                    let page_no = u32::from_be_bytes([
                        wal[pos],
                        wal[pos + 1],
                        wal[pos + 2],
                        wal[pos + 3],
                    ]);
                    if page_no >= 1 {
                        pages.insert(page_no, &wal[pos + 24..pos + 24 + page_size]);
                    }
                    pos += frame_stride;
                }
            }
        }
    }

    let x_table_max_local = usable_size - 35;
    let x_index_max_local = ((usable_size - 12) * 64 / 255).saturating_sub(23);
    let m_min_local = ((usable_size - 12) * 32 / 255).saturating_sub(23);
    let mut results = Vec::new();

    for (&page_no, &page) in &pages {
        let hdr_off = if page_no == 1 { 100 } else { 0 };
        if hdr_off + 8 > page.len() {
            continue;
        }
        let page_type = page[hdr_off];
        // Support Table B-Tree Leaf (0x0D), Index B-Tree Leaf (0x0A — used by WITHOUT ROWID tables
        // like Codex's `settings`), and Index B-Tree Interior (0x02 — WITHOUT ROWID interior cells).
        let (ptr_start, is_table_leaf, is_index_interior) = match page_type {
            0x0D => (hdr_off + 8, true, false),
            0x0A => (hdr_off + 8, false, false),
            0x02 if hdr_off + 12 <= page.len() => (hdr_off + 12, false, true),
            _ => continue,
        };
        let cell_count = u16::from_be_bytes([page[hdr_off + 3], page[hdr_off + 4]]) as usize;
        if ptr_start + cell_count * 2 > page.len() {
            continue;
        }
        let x_max_local = if is_table_leaf {
            x_table_max_local
        } else {
            x_index_max_local
        };

        for ci in 0..cell_count {
            let mut cell_off =
                u16::from_be_bytes([page[ptr_start + ci * 2], page[ptr_start + ci * 2 + 1]])
                    as usize;
            if is_index_interior {
                cell_off = cell_off.saturating_add(4); // skip 4-byte left child page pointer
            }
            if cell_off >= usable_size {
                continue;
            }
            let Some((payload_len_u64, after_plen)) = read_sqlite_varint(page, cell_off) else {
                continue;
            };
            let payload_start = if is_table_leaf {
                let Some((_rowid, after_rowid)) = read_sqlite_varint(page, after_plen) else {
                    continue;
                };
                after_rowid
            } else {
                after_plen
            };
            let payload_len = payload_len_u64 as usize;
            if payload_len == 0 || payload_len > 16 * 1024 * 1024 {
                continue;
            }

            let inline_len = if payload_len <= x_max_local {
                payload_len
            } else {
                let k = m_min_local + ((payload_len - m_min_local) % (usable_size - 4));
                if k <= x_max_local { k } else { m_min_local }
            };
            if payload_start + inline_len > usable_size {
                continue;
            }

            // Reassemble full record payload (inline + optional overflow chain)
            let mut payload = Vec::with_capacity(payload_len);
            payload.extend_from_slice(&page[payload_start..payload_start + inline_len]);
            if inline_len < payload_len {
                if payload_start + inline_len + 4 > usable_size {
                    continue;
                }
                let mut next_pg = u32::from_be_bytes([
                    page[payload_start + inline_len],
                    page[payload_start + inline_len + 1],
                    page[payload_start + inline_len + 2],
                    page[payload_start + inline_len + 3],
                ]);
                let mut hops = 0usize;
                while payload.len() < payload_len && next_pg != 0 && hops < 4096 {
                    hops += 1;
                    let Some(&ov_page) = pages.get(&next_pg) else {
                        break;
                    };
                    if usable_size < 4 || ov_page.len() < usable_size {
                        break;
                    }
                    next_pg =
                        u32::from_be_bytes([ov_page[0], ov_page[1], ov_page[2], ov_page[3]]);
                    let take = (payload_len - payload.len()).min(usable_size - 4);
                    payload.extend_from_slice(&ov_page[4..4 + take]);
                }
                if payload.len() != payload_len {
                    continue;
                }
            }

            // Parse SQLite record header for 3-column (scope, key, value) rows
            let Some((hdr_len_u64, mut hpos)) = read_sqlite_varint(&payload, 0) else {
                continue;
            };
            let hdr_len = hdr_len_u64 as usize;
            if hdr_len == 0 || hdr_len > payload.len() {
                continue;
            }
            let mut serials = Vec::with_capacity(4);
            while hpos < hdr_len {
                let Some((st, next_hpos)) = read_sqlite_varint(&payload, hpos) else {
                    serials.clear();
                    break;
                };
                serials.push(st);
                hpos = next_hpos;
            }
            if serials.len() != 3 {
                continue;
            }
            // Key (col 1) and value (col 2) must be UTF-8 text (odd serial >= 13)
            if serials[1] < 13 || serials[1] % 2 == 0 || serials[2] < 13 || serials[2] % 2 == 0 {
                continue;
            }
            let (Some(len0), Some(len1), Some(len2)) = (
                sqlite_serial_type_len(serials[0]),
                sqlite_serial_type_len(serials[1]),
                sqlite_serial_type_len(serials[2]),
            ) else {
                continue;
            };
            let key_start = hdr_len + len0;
            let val_start = key_start + len1;
            let val_end = val_start + len2;
            if val_end > payload.len() {
                continue;
            }
            let Ok(key_str) = std::str::from_utf8(&payload[key_start..val_start]) else {
                continue;
            };
            if !key_matcher(key_str) {
                continue;
            }
            if let Ok(val_str) = std::str::from_utf8(&payload[val_start..val_end]) {
                results.push((key_str.to_string(), val_str.to_string()));
            }
        }
    }

    results
}

fn parse_cloud_env_entries_from_array(arr: &[Value], out: &mut HashMap<String, CodexCloudEnvironment>) {
    for item in arr {
        let Some(id) = item
            .get("id")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = item
            .get("name")
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        let is_owner = item
            .get("isOwner")
            .and_then(|v| v.as_bool())
            .unwrap_or(false);
        let is_default = id == "asenvcfg_base";
        let repositories: Vec<String> = item
            .get("repositories")
            .and_then(|v| v.as_array())
            .map(|repos| {
                repos
                    .iter()
                    .filter_map(|r| {
                        r.get("repositoryId")
                            .or_else(|| r.get("name"))
                            .and_then(|s| s.as_str())
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                            .map(|s| s.to_string())
                    })
                    .collect()
            })
            .unwrap_or_default();

        out.entry(id.to_string())
            .and_modify(|existing| {
                if existing.repositories.is_empty() && !repositories.is_empty() {
                    existing.repositories = repositories.clone();
                }
                if is_owner {
                    existing.is_owner = true;
                }
            })
            .or_insert(CodexCloudEnvironment {
                id: id.to_string(),
                name,
                is_owner,
                is_default,
                repositories,
            });
    }
}

fn parse_codex_cloud_environments_from_settings(
    pairs: &[(String, String)],
) -> Vec<CodexCloudEnvironment> {
    let mut map: HashMap<String, CodexCloudEnvironment> = HashMap::new();
    for (key, val) in pairs {
        let Ok(parsed) = serde_json::from_str::<Value>(val) else {
            continue;
        };
        if key == "environment-catalog-cache-v2" {
            if let Some(arr) = parsed.get("data").and_then(|v| v.as_array()) {
                parse_cloud_env_entries_from_array(arr, &mut map);
            }
        } else if key.starts_with("query-seed:cloud-v2-settings-configs-v1:") {
            if let Some(arr) = parsed.as_array() {
                parse_cloud_env_entries_from_array(arr, &mut map);
            }
        }
    }
    let mut list: Vec<CodexCloudEnvironment> = map.into_values().collect();
    // Show user-owned named cloud environments first, then non-default shared, then Default environment last.
    list.sort_by(|a, b| {
        a.is_default
            .cmp(&b.is_default)
            .then_with(|| b.is_owner.cmp(&a.is_owner))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    list
}

/// Discovers all OpenAI Codex Cloud environments cached locally by the official Codex App.
/// Zero external binaries or crates required — reads `%USERPROFILE%\.codex\.codex-global-state.sqlite`
/// (plus WAL overlay) directly in pure Rust.
pub fn discover_codex_cloud_environments() -> Vec<CodexCloudEnvironment> {
    let Some(home) = codex_home_dir() else {
        return Vec::new();
    };
    let db_path = home.join(".codex-global-state.sqlite");
    let Ok(db_bytes) = std::fs::read(&db_path) else {
        return Vec::new();
    };
    let wal_path = home.join(".codex-global-state.sqlite-wal");
    let wal_bytes = std::fs::read(&wal_path).ok();

    let pairs = extract_codex_sqlite_settings(&db_bytes, wal_bytes.as_deref(), |k| {
        k == "environment-catalog-cache-v2"
            || k.starts_with("query-seed:cloud-v2-settings-configs-v1:")
    });
    parse_codex_cloud_environments_from_settings(&pairs)
}

/// Resolves a user-supplied Codex Cloud environment identifier OR display name
/// (e.g. `"SoulRogue"`) to the exact server-accepted `env_id` (`...~asenvcfg_...`).
pub(crate) fn resolve_codex_cloud_env_id(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let envs = discover_codex_cloud_environments();
    if let Some(exact) = envs.iter().find(|e| e.id == trimmed) {
        return exact.id.clone();
    }
    if let Some(by_name) = envs
        .iter()
        .find(|e| e.name.eq_ignore_ascii_case(trimmed))
    {
        return by_name.id.clone();
    }
    trimmed.to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_policy(readonly: bool) -> AcpPermissionPolicy {
        AcpPermissionPolicy::for_workspace(
            PathBuf::from(r"D:\Workspace\DemoProject"),
            readonly,
            vec!["/unrealengine/".into(), "/engine/source/".into()],
        )
    }

    #[test]
    fn parses_codex_app_server_model_list() {
        let res = json!({
            "data": [
                {
                    "id": "gpt-6.3-astra",
                    "model": "gpt-6.3-astra",
                    "displayName": "GPT-6.3 Astra",
                    "hidden": false,
                    "defaultReasoningEffort": "medium",
                    "supportedReasoningEfforts": [
                        {"reasoningEffort": "low", "description": "Fast"},
                        {"reasoningEffort": "medium", "description": "Balanced"},
                        {"reasoningEffort": "high", "description": "Deep"},
                        {"reasoningEffort": "max", "description": "Max"}
                    ],
                    "isDefault": true
                },
                {
                    "id": "internal-hidden",
                    "model": "internal-hidden",
                    "displayName": "Hidden",
                    "hidden": true,
                    "isDefault": false
                },
                {
                    "id": "gpt-6.2-sol",
                    "model": "gpt-6.2-sol",
                    "displayName": "GPT-6.2 Sol",
                    "hidden": false,
                    "isDefault": false
                }
            ],
            "nextCursor": null
        });

        let (models, default_id) = parse_codex_app_server_models(&res);
        assert_eq!(models.len(), 2);
        assert_eq!(default_id.as_deref(), Some("gpt-6.3-astra"));
        assert_eq!(models[0].name, "GPT-6.3 Astra");
        assert!(models[0].is_default);
        assert_eq!(models[0].default_reasoning_effort.as_deref(), Some("medium"));
        assert_eq!(
            models[0].supported_reasoning_efforts,
            vec!["low", "medium", "high", "max"]
        );
        assert_eq!(models[1].id, "gpt-6.2-sol");
    }

    #[test]
    fn extracts_codex_reasoning_effort_from_extra_args() {
        let extract_codex_reasoning_effort = |args: &str| {
            CodexTurnOptions::parse(&split_shell_args(args)).effort
        };
        assert_eq!(
            extract_codex_reasoning_effort("-c model_reasoning_effort=medium").as_deref(),
            Some("medium")
        );
        assert_eq!(
            extract_codex_reasoning_effort("--sandbox workspace-write --config model_reasoning_effort=\"high\"").as_deref(),
            Some("high")
        );
        assert_eq!(
            extract_codex_reasoning_effort("--effort xhigh").as_deref(),
            Some("xhigh")
        );
        assert_eq!(
            extract_codex_reasoning_effort("-c foo=bar"),
            None
        );
    }

    #[test]
    fn codex_turn_options_apply_explicit_overrides_only() {
        for (args, expected) in [
            ("--sandbox workspace-write", json!({})),
            ("-c model_reasoning_effort=high -c service_tier=fast",
             json!({"effort":"high","serviceTier":"priority"})),
            ("--effort=xhigh --service-tier default --config=service_tier=priority -c model_reasoning_effort=low",
             json!({"effort":"xhigh","serviceTier":"default"})),
            ("--config service_tier=\"priority\"", json!({"serviceTier":"priority"})),
        ] {
            let mut params = json!({});
            CodexTurnOptions::parse(&split_shell_args(args)).apply(&mut params);
            assert_eq!(params, expected, "{args}");
        }
    }

    #[test]
    fn codex_command_approval_blocks_dangerous_cpp_and_readonly_mutations() {
        let worker_policy = test_policy(false);
        let sup_policy = test_policy(true);

        // Destructive git command blocked
        let res = evaluate_codex_command_approval(
            &json!({ "command": "git reset --hard HEAD~1", "cwd": "D:\\Workspace\\DemoProject" }),
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));

        // C++ UBT build blocked
        let res = evaluate_codex_command_approval(
            &json!({ "command": ["UnrealBuildTool.exe", "DemoEditor"], "cwd": "D:\\Workspace\\DemoProject" }),
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));

        // Safe TypeScript build allowed in worker mode
        let res = evaluate_codex_command_approval(
            &json!({ "command": "npm run build", "cwd": "D:\\Workspace\\DemoProject\\TypeScript" }),
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Allow { .. }));

        // Mutating command blocked in read-only supervisor mode
        let res = evaluate_codex_command_approval(
            &json!({ "command": "npm run build", "cwd": "D:\\Workspace\\DemoProject\\TypeScript" }),
            &sup_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));

        // Explicit read-only commandAction allowed even in supervisor mode
        let res = evaluate_codex_command_approval(
            &json!({
                "command": "rg AppConfig",
                "cwd": "D:\\Workspace\\DemoProject",
                "commandActions": [{ "type": "search" }]
            }),
            &sup_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Allow { .. }));
    }

    #[test]
    fn codex_file_change_approval_blocks_engine_outside_workspace_and_readonly() {
        let worker_policy = test_policy(false);
        let sup_policy = test_policy(true);

        // Engine source edit blocked
        let res = evaluate_codex_file_change_approval(
            &json!({ "itemId": "fc_1" }),
            &[r"D:\Workspace\DemoProject\UnrealEngine\Engine\Source\Runtime\Core.cpp".into()],
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));

        // Outside workspace edit blocked
        let res = evaluate_codex_file_change_approval(
            &json!({ "itemId": "fc_2", "grantRoot": r"C:\Windows\System32" }),
            &[r"C:\Windows\System32\drivers\etc\hosts".into()],
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));

        // Safe workspace TS edit allowed for worker
        let res = evaluate_codex_file_change_approval(
            &json!({ "itemId": "fc_3" }),
            &[r"D:\Workspace\DemoProject\TypeScript\Core\Test.ts".into()],
            &worker_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Allow { .. }));

        // Same edit blocked for read-only supervisor
        let res = evaluate_codex_file_change_approval(
            &json!({ "itemId": "fc_3" }),
            &[r"D:\Workspace\DemoProject\TypeScript\Core\Test.ts".into()],
            &sup_policy,
        );
        assert!(matches!(res, AcpPermissionDecision::Deny { .. }));
    }

    #[test]
    fn extracts_npm_shim_js_entry_from_ps1_and_cmd() {
        let ps1 = r#"& "$basedir/node.exe" "$basedir/node_modules/@openai/codex/bin/codex.js" $args"#;
        assert_eq!(
            extract_npm_shim_js_target(ps1).as_deref(),
            Some("node_modules/@openai/codex/bin/codex.js")
        );

        let cmd = r#"@"%_prog%"  "%dp0%\node_modules\@openai\codex\bin\codex.js" %*"#;
        assert_eq!(
            extract_npm_shim_js_target(cmd).as_deref(),
            Some(r"node_modules\@openai\codex\bin\codex.js")
        );
    }

    #[test]
    fn supervisor_verdict_schema_has_required_fields() {
        let schema = supervisor_verdict_output_schema();
        assert_eq!(schema["type"], "object");
        assert_eq!(schema["additionalProperties"], false);
        let req = schema["required"].as_array().unwrap();
        assert!(req.iter().any(|v| v == "verdict"));
        assert!(req.iter().any(|v| v == "summary"));
        assert!(req.iter().any(|v| v == "feedback"));
    }

    #[test]
    fn parses_codex_cloud_environment_catalog_and_sorts_owned_first() {
        let pairs = vec![(
            "environment-catalog-cache-v2".to_string(),
            r#"{
                "accountId": "acc-1",
                "data": [
                    {"id":"asenvcfg_base","provider":"caas","name":"Default environment","isOwner":false,"repositories":[]},
                    {"id":"acc-1~asenvcfg_abc123","provider":"caas","name":"SoulRogue","isOwner":true,"repositories":[{"repositoryId":"zeronecpp/SoulRogue"}]}
                ]
            }"#
            .to_string(),
        )];
        let envs = parse_codex_cloud_environments_from_settings(&pairs);
        assert_eq!(envs.len(), 2);
        assert_eq!(envs[0].name, "SoulRogue");
        assert_eq!(envs[0].id, "acc-1~asenvcfg_abc123");
        assert!(envs[0].is_owner);
        assert!(!envs[0].is_default);
        assert_eq!(envs[0].repositories, vec!["zeronecpp/SoulRogue"]);

        assert_eq!(envs[1].name, "Default environment");
        assert_eq!(envs[1].id, "asenvcfg_base");
        assert!(envs[1].is_default);
    }

    #[test]
    fn sqlite_scanner_reads_real_codex_global_state_if_present() {
        let Some(home) = codex_home_dir() else {
            return;
        };
        let db = home.join(".codex-global-state.sqlite");
        if !db.is_file() {
            return;
        }
        let envs = discover_codex_cloud_environments();
        // If Codex App cached any cloud environments on this machine, verify they decode cleanly.
        for e in &envs {
            assert!(!e.id.is_empty());
            assert!(!e.name.is_empty());
            eprintln!("Discovered Codex Cloud env: {} -> {} ({:?})", e.name, e.id, e.repositories);
        }
    }

    #[test]
    fn extracts_codex_error_info_and_detects_quota_errors() {
        assert_eq!(
            extract_codex_error_info(&json!({ "codexErrorInfo": "usageLimitExceeded" })).as_deref(),
            Some("usageLimitExceeded")
        );
        assert_eq!(
            extract_codex_error_info(&json!({ "codexErrorInfo": { "type": "rateLimitExceeded" } })).as_deref(),
            Some("rateLimitExceeded")
        );
        assert_eq!(
            extract_codex_error_info(&json!({ "codex_error_info": { "usageLimitExceeded": {} } })).as_deref(),
            Some("usageLimitExceeded")
        );
        assert_eq!(extract_codex_error_info(&json!({ "message": "oops" })), None);

        assert!(is_codex_quota_error(Some("usageLimitExceeded"), "something failed"));
        assert!(is_codex_quota_error(Some("rateLimitExceeded"), ""));
        assert!(is_codex_quota_error(None, "You've hit your usage limit."));
        assert!(!is_codex_quota_error(Some("networkTimeout"), "connection reset by peer"));
    }

    #[test]
    fn extracts_codex_quota_hint_from_rate_limit_snapshots() {
        let now_secs: u64 = 1_800_000_000;
        let now_ms: u64 = now_secs * 1000;

        // 1. Primary 5-hour window exhausted (Unix seconds) -> exact reset ms, not weekly
        let primary_snap = json!({
            "rateLimits": {
                "limitId": "codex",
                "primary": {
                    "usedPercent": 100,
                    "windowDurationMins": 300,
                    "resetsAt": now_secs + 1200
                },
                "secondary": {
                    "usedPercent": 42,
                    "windowDurationMins": 10080,
                    "resetsAt": now_secs + 86_400 * 3
                }
            }
        });
        let hint = extract_codex_quota_hint_from_snapshot(
            &primary_snap,
            now_ms,
            true,
            "Codex account/rateLimits/read",
        );
        assert_eq!(hint.reset_at_ms, Some((now_secs + 1200) * 1000));
        assert!(!hint.is_weekly_cap);
        assert!(hint.confirmed_quota_error);
        assert!(hint.source.contains("5h窗口"));
        assert!(hint.source.contains("100%"));

        // 2. Both primary and secondary weekly exhausted -> picks weekly (later resetsAt)
        let both_snap = json!({
            "rateLimits": {
                "primary": {
                    "usedPercent": 100,
                    "windowDurationMins": 300,
                    "resetsAt": now_secs + 1200
                },
                "secondary": {
                    "usedPercent": 100,
                    "windowDurationMins": 10080,
                    "resetsAt": now_secs + 86_400 * 3
                }
            }
        });
        let hint_both = extract_codex_quota_hint_from_snapshot(
            &both_snap,
            now_ms,
            true,
            "Codex account/rateLimits/read",
        );
        assert_eq!(hint_both.reset_at_ms, Some((now_secs + 86_400 * 3) * 1000));
        assert!(hint_both.is_weekly_cap);

        // 3. rateLimitsByLimitId.codex at 98% (cache lag) -> still picked
        let lag_snap = json!({
            "rateLimitsByLimitId": {
                "codex": {
                    "primary": {
                        "usedPercent": 98,
                        "windowDurationMins": 300,
                        "resetsAt": now_secs + 900
                    }
                }
            }
        });
        let hint_lag = extract_codex_quota_hint_from_snapshot(
            &lag_snap,
            now_ms,
            true,
            "Codex account/rateLimits/updated 缓存",
        );
        assert_eq!(hint_lag.reset_at_ms, Some((now_secs + 900) * 1000));
        assert!(!hint_lag.is_weekly_cap);

        // 4. Stale snapshot (20% used) -> reset_at_ms is None so text fallback runs
        let stale_snap = json!({
            "rateLimits": {
                "primary": {
                    "usedPercent": 20,
                    "windowDurationMins": 300,
                    "resetsAt": now_secs + 3600
                }
            }
        });
        let hint_stale = extract_codex_quota_hint_from_snapshot(
            &stale_snap,
            now_ms,
            true,
            "Codex account/rateLimits/read",
        );
        assert_eq!(hint_stale.reset_at_ms, None);
        assert!(!hint_stale.is_weekly_cap);
        assert!(hint_stale.confirmed_quota_error);

        // 5. Millisecond resetsAt timestamp supported; past timestamp ignored
        let ms_and_past = json!({
            "rateLimits": {
                "primary": {
                    "usedPercent": 100,
                    "windowDurationMins": 300,
                    "resetsAt": now_secs - 60
                },
                "secondary": {
                    "usedPercent": 100,
                    "windowDurationMins": 300,
                    "resetsAt": now_ms + 600_000
                }
            }
        });
        let hint_ms = extract_codex_quota_hint_from_snapshot(
            &ms_and_past,
            now_ms,
            true,
            "Codex account/rateLimits/read",
        );
        assert_eq!(hint_ms.reset_at_ms, Some(now_ms + 600_000));
        assert!(!hint_ms.is_weekly_cap);
    }
}
