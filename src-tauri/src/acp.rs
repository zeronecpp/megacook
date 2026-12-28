use crate::ade::{
    append_image_paths_to_prompt, base64_encode, kill_process_tree, mime_for_image_ext,
    parse_acp_session_models, parse_iso8601_epoch_ms, resolve_cli_on_machine,
    wrap_windows_executable, AgentProfile, AgentProvider, RuntimeInfo, SteerPayload,
};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const ACP_HANDSHAKE_TIMEOUT_SECS: u64 = 20;
const ACP_SESSION_LOAD_TIMEOUT_SECS: u64 = 30;
const ACP_GRACEFUL_CLOSE_MS: u64 = 2000;
const ACP_MAX_INLINE_IMAGE_BYTES: u64 = 15 * 1024 * 1024;
const ACP_CANCEL_GRACE_MS: u64 = 2500;
const MAX_CONSECUTIVE_TOOL_ERRORS: u32 = 5;
const MAX_CONSECUTIVE_PERMISSION_DENIALS: u32 = 3;

#[derive(Debug, Clone)]
pub struct AcpLaunchSpec {
    pub program: String,
    pub args: Vec<String>,
    pub preview: String,
}

#[derive(Debug, Clone)]
pub struct AcpPermissionPolicy {
    pub workspace_root: PathBuf,
    pub readonly_mode: bool,
    pub protected_path_fragments: Vec<String>,
}

impl AcpPermissionPolicy {
    pub fn for_workspace(
        workspace_root: PathBuf,
        readonly_mode: bool,
        protected_path_fragments: Vec<String>,
    ) -> Self {
        Self {
            workspace_root,
            readonly_mode,
            protected_path_fragments,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpPermissionDecision {
    Allow { reason: String },
    Deny { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AcpTurnStopKind {
    EndTurn,
    Cancelled,
    Steered,
    GuardInterrupted(String),
    Failed(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredQuotaHint {
    /// Exact Unix epoch timestamp in milliseconds when the blocking quota window resets.
    pub reset_at_ms: Option<u64>,
    /// True when the exhausted window is a long/weekly window (e.g., windowDurationMins >= 1440).
    pub is_weekly_cap: bool,
    /// Human-readable source label (e.g., "Codex account/rateLimits/read (300m, 100%)").
    pub source: String,
    /// True when the protocol explicitly reported a quota/rate-limit error (e.g., codexErrorInfo).
    pub confirmed_quota_error: bool,
}

#[derive(Debug, Clone)]
pub struct AcpTurnResult {
    pub stop_kind: AcpTurnStopKind,
    pub stdout_lines: Vec<String>,
    pub denied_permissions: u32,
    pub steer_message: Option<String>,
    pub quota_hint: Option<StructuredQuotaHint>,
}

/// Resolves whether a local `AgentProfile` can be driven through a persistent ACP session.
/// Returns `None` for SSH remote agents, Custom CLIs, or providers lacking a local ACP binary/adapter
/// so callers seamlessly fall back to the existing CLI transport.
pub fn resolve_acp_launch_spec(
    agent: &AgentProfile,
    runtimes: &[RuntimeInfo],
) -> Option<AcpLaunchSpec> {
    if agent
        .ssh
        .as_ref()
        .is_some_and(|s| s.enabled && !s.host.trim().is_empty())
    {
        return None;
    }

    let cached_exe = runtimes
        .iter()
        .find(|r| r.provider == agent.provider && r.available)
        .and_then(|r| r.resolved_path.clone());
    let resolved_exe = match cached_exe {
        Some(ref p) if Path::new(p).is_file() => Some(p.clone()),
        fallback => {
            let cli_name = match agent.provider {
                AgentProvider::Cursor => Some("cursor-agent"),
                AgentProvider::Codebuddy => Some("codebuddy"),
                AgentProvider::Antigravity => Some("agy"),
                AgentProvider::Gemini => Some("gemini"),
                AgentProvider::Opencode => Some("opencode"),
                _ => None,
            };
            cli_name.and_then(resolve_cli_on_machine).or(fallback)
        }
    };

    match agent.provider {
        AgentProvider::Cursor => {
            let exe = resolved_exe?;
            let (program, args) = wrap_windows_executable(&exe, vec!["acp".into()]);
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "cursor-agent acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Codebuddy => {
            let exe = resolved_exe?;
            let (program, args) = wrap_windows_executable(&exe, vec!["--acp".into()]);
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "codebuddy --acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Antigravity => {
            let exe = resolved_exe?;
            let (program, args) = wrap_windows_executable(&exe, vec!["acp".into()]);
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "agy acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Gemini => {
            let exe = resolved_exe?;
            let (program, args) = wrap_windows_executable(&exe, vec!["--experimental-acp".into()]);
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "gemini --experimental-acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Opencode => {
            let exe = resolved_exe?;
            let (program, args) = wrap_windows_executable(&exe, vec!["acp".into()]);
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "opencode acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Claude => {
            // Optional official ACP adapter; transparently falls back to CLI if not installed.
            let adapter = resolve_cli_on_machine("claude-agent-acp")?;
            let (program, args) = wrap_windows_executable(&adapter, Vec::new());
            Some(AcpLaunchSpec {
                program,
                args,
                preview: format!(
                    "claude-agent-acp{}",
                    if agent.model.is_empty() {
                        String::new()
                    } else {
                        format!(" [model={}]", agent.model)
                    }
                ),
            })
        }
        AgentProvider::Codex => {
            // Official OpenAI `codex` uses its first-class `codex app-server --stdio` protocol
            // (see `crate::codex_app_server`), not a third-party ACP shim.
            None
        }
        AgentProvider::Custom => None,
    }
}

/// Evaluates an incoming ACP `session/request_permission` payload against deterministic safety rules.
/// Protects engine source (`UnrealEngine/`), blocks C++ compilation, blocks destructive shell/git ops,
/// enforces read-only mode for Supervisor runs, and auto-approves safe workspace operations.
pub fn evaluate_permission_request(
    params: &Value,
    policy: &AcpPermissionPolicy,
) -> AcpPermissionDecision {
    let title = params
        .get("title")
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let description = params
        .get("description")
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    let tool_call = params
        .get("toolCall")
        .or_else(|| params.get("subject").and_then(|s| s.get("toolCall")));
    let tool_kind = tool_call
        .and_then(|tc| tc.get("kind"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let tool_title = tool_call
        .and_then(|tc| tc.get("title"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();
    let tool_name = tool_call
        .and_then(|tc| tc.get("name"))
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    let command_text = params
        .get("subject")
        .and_then(|s| s.get("command"))
        .and_then(|v| v.as_str())
        .or_else(|| {
            tool_call
                .and_then(|tc| tc.get("rawInput"))
                .and_then(|ri| {
                    ri.get("command")
                        .or_else(|| ri.get("cmd"))
                        .and_then(|v| v.as_str())
                })
        })
        .unwrap_or_default();

    let raw_input_str = tool_call
        .and_then(|tc| tc.get("rawInput"))
        .map(|v| v.to_string())
        .unwrap_or_default();

    let combined = format!(
        "{}\n{}\n{}\n{}\n{}\n{}",
        title, description, tool_title, tool_name, command_text, raw_input_str
    );

    // Classify read-only operations
    let is_read_op = matches!(tool_kind.as_str(), "read" | "search" | "fetch" | "think")
        || matches!(
            tool_name.as_str(),
            "read"
                | "read_file"
                | "grep"
                | "glob"
                | "search"
                | "list_dir"
                | "find_files"
                | "codebase_search"
        );
    let is_mutating_op = matches!(tool_kind.as_str(), "edit" | "delete" | "move" | "execute")
        || !command_text.trim().is_empty()
        || tool_name.contains("write")
        || tool_name.contains("edit")
        || tool_name.contains("delete")
        || tool_name.contains("shell")
        || tool_name.contains("bash")
        || tool_name.contains("exec")
        || tool_name.contains("terminal");

    let label = short_perm_label(title, tool_title, command_text);
    let target_paths = extract_candidate_paths(tool_call, params);
    evaluate_guard_rules(
        &label,
        &combined,
        &target_paths,
        is_read_op,
        is_mutating_op,
        policy,
    )
}

/// Shared deterministic safety policy used by both ACP (`session/request_permission`)
/// and official Codex App Server (`item/*/requestApproval`).
pub(crate) fn evaluate_guard_rules(
    label: &str,
    combined_text: &str,
    target_paths: &[String],
    is_read_op: bool,
    is_mutating_op: bool,
    policy: &AcpPermissionPolicy,
) -> AcpPermissionDecision {
    let combined_lower = combined_text.to_ascii_lowercase();

    // 1. Read-only mode (Supervisor) rejects every mutating/shell operation
    if policy.readonly_mode && is_mutating_op && !is_read_op {
        return AcpPermissionDecision::Deny {
            reason: format!("只读监控模式禁止写入或执行命令 ({})", label),
        };
    }

    // 2. Hard-deny destructive shell / git operations
    let destructive_patterns = [
        "git reset --hard",
        "git clean -fd",
        "git clean -fx",
        "git push --force",
        "git push -f",
        "rm -rf",
        "rm -fr",
        "rmdir /s",
        "remove-item -recurse -force",
        "del /s /q",
        "format ",
        "shutdown ",
    ];
    for pat in destructive_patterns {
        if combined_lower.contains(pat) {
            return AcpPermissionDecision::Deny {
                reason: format!("命中高危破坏性命令黑名单 (`{}`)", pat.trim()),
            };
        }
    }

    // 3. Hard-deny C++ / UnrealBuildTool compilation
    let cpp_build_patterns = [
        "unrealbuildtool",
        "build-editor",
        "msbuild",
        "devenv",
        "build.bat",
        "ubt.exe",
    ];
    if is_mutating_op {
        for pat in cpp_build_patterns {
            if combined_lower.contains(pat) {
                return AcpPermissionDecision::Deny {
                    reason: format!("禁止自动执行 C++ / UBT 编译 (`{}`)", pat),
                };
            }
        }
    }

    // 4. Hard-deny modifying configured protected paths (e.g. engine source trees)
    let protected_fragments: Vec<String> = policy
        .protected_path_fragments
        .iter()
        .map(|s| s.replace('\\', "/").trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .collect();
    if !protected_fragments.is_empty() && is_mutating_op {
        let mut matched_protected: Option<&str> = None;
        for p in target_paths {
            let norm = p.replace('\\', "/").to_ascii_lowercase();
            for frag in &protected_fragments {
                let bare = frag.trim_start_matches('/');
                if norm.contains(frag.as_str()) || (!bare.is_empty() && norm.starts_with(bare)) {
                    matched_protected = Some(frag.as_str());
                    break;
                }
            }
            if matched_protected.is_some() {
                break;
            }
        }
        if matched_protected.is_none() {
            let norm_all = combined_lower.replace('\\', "/");
            for frag in &protected_fragments {
                if norm_all.contains(frag.as_str()) {
                    matched_protected = Some(frag.as_str());
                    break;
                }
            }
        }
        if let Some(frag) = matched_protected {
            return AcpPermissionDecision::Deny {
                reason: format!("禁止修改受保护路径 (`{}`)", frag),
            };
        }
    }

    // 5. Block writes to absolute paths clearly outside the workspace root
    if is_mutating_op && !is_read_op {
        let ws_norm = normalize_path_for_prefix(&policy.workspace_root);
        if !ws_norm.is_empty() {
            for p in target_paths {
                let candidate = Path::new(p);
                if candidate.is_absolute() {
                    let cand_norm = normalize_path_for_prefix(candidate);
                    if !cand_norm.is_empty() && !cand_norm.starts_with(&ws_norm) {
                        return AcpPermissionDecision::Deny {
                            reason: format!("拒绝工作区外越界写入: {}", p),
                        };
                    }
                }
            }
        }
    }

    AcpPermissionDecision::Allow {
        reason: label.to_string(),
    }
}

fn short_perm_label(title: &str, tool_title: &str, command: &str) -> String {
    let pick = if !command.trim().is_empty() {
        command.trim()
    } else if !tool_title.trim().is_empty() {
        tool_title.trim()
    } else if !title.trim().is_empty() {
        title.trim()
    } else {
        "tool call"
    };
    if pick.chars().count() > 96 {
        format!("{}…", pick.chars().take(96).collect::<String>())
    } else {
        pick.to_string()
    }
}

fn normalize_path_for_prefix(p: &Path) -> String {
    let canonical = std::fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    let s = canonical.to_string_lossy().replace('\\', "/");
    let stripped = s.strip_prefix("//?/").unwrap_or(&s);
    let mut norm = stripped.trim_end_matches('/').to_ascii_lowercase();
    if !norm.is_empty() {
        norm.push('/');
    }
    norm
}

fn extract_candidate_paths(tool_call: Option<&Value>, params: &Value) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(tc) = tool_call {
        if let Some(locs) = tc.get("locations").and_then(|v| v.as_array()) {
            for loc in locs {
                if let Some(p) = loc.get("path").and_then(|v| v.as_str()) {
                    out.push(p.to_string());
                }
            }
        }
        if let Some(ri) = tc.get("rawInput").and_then(|v| v.as_object()) {
            for key in ["path", "file_path", "filePath", "target_file", "targetPath", "cwd"] {
                if let Some(p) = ri.get(key).and_then(|v| v.as_str()) {
                    out.push(p.to_string());
                }
            }
        }
    }
    if let Some(cwd) = params
        .get("subject")
        .and_then(|s| s.get("cwd"))
        .and_then(|v| v.as_str())
    {
        out.push(cwd.to_string());
    }
    out
}

/// Selects the best ACP `optionId` for an Allow or Deny decision.
pub fn select_permission_option_id(params: &Value, allow: bool) -> Option<String> {
    let options = params.get("options")?.as_array()?;
    let preferred_kinds: &[&str] = if allow {
        &["allow_once", "allow_always"]
    } else {
        &["reject_once", "reject_always"]
    };
    for kind in preferred_kinds {
        if let Some(opt) = options
            .iter()
            .find(|o| o.get("kind").and_then(|v| v.as_str()) == Some(*kind))
        {
            if let Some(id) = opt
                .get("optionId")
                .or_else(|| opt.get("option_id"))
                .and_then(|v| v.as_str())
            {
                return Some(id.to_string());
            }
        }
    }
    // Fallback by name substring
    for opt in options {
        let name = opt
            .get("name")
            .and_then(|v| v.as_str())
            .unwrap_or_default()
            .to_ascii_lowercase();
        let matches = if allow {
            name.contains("allow") || name.contains("approve") || name.contains("yes")
        } else {
            name.contains("reject") || name.contains("deny") || name.contains("no")
        };
        if matches {
            if let Some(id) = opt
                .get("optionId")
                .or_else(|| opt.get("option_id"))
                .and_then(|v| v.as_str())
            {
                return Some(id.to_string());
            }
        }
    }
    None
}

#[derive(Debug, Default)]
pub struct AnomalyTracker {
    consecutive_tool_errors: u32,
    consecutive_permission_denials: u32,
    last_error_key: Option<String>,
}

impl AnomalyTracker {
    pub fn record_tool_status(&mut self, tool_key: &str, status: &str) -> Option<String> {
        let lower = status.to_ascii_lowercase();
        if lower == "failed" || lower == "error" {
            if self.last_error_key.as_deref() == Some(tool_key) {
                self.consecutive_tool_errors += 1;
            } else {
                self.consecutive_tool_errors = self.consecutive_tool_errors.saturating_add(1);
                self.last_error_key = Some(tool_key.to_string());
            }
            if self.consecutive_tool_errors >= MAX_CONSECUTIVE_TOOL_ERRORS {
                return Some(format!(
                    "连续 {} 次工具调用失败（最近: {}），触发 ACP 过程异常打断",
                    self.consecutive_tool_errors, tool_key
                ));
            }
        } else if lower == "completed" || lower == "succeeded" {
            self.consecutive_tool_errors = 0;
            self.last_error_key = None;
        }
        None
    }

    pub fn record_permission_denial(&mut self, reason: &str) -> Option<String> {
        self.consecutive_permission_denials += 1;
        if self.consecutive_permission_denials >= MAX_CONSECUTIVE_PERMISSION_DENIALS {
            return Some(format!(
                "连续 {} 次触发权限安全拦截（最近: {}），已通过 session/cancel 中止回合",
                self.consecutive_permission_denials, reason
            ));
        }
        None
    }

    pub fn record_permission_allow(&mut self) {
        self.consecutive_permission_denials = 0;
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParsedAcpUpdate {
    MessageChunk(String),
    ToolEvent {
        tool_call_id: String,
        title: String,
        status: String,
    },
    PlanSummary(String),
}

/// Decodes an ACP `session/update` params object (supports both v1 and v2 field layouts).
pub fn parse_acp_session_update(params: &Value) -> Vec<ParsedAcpUpdate> {
    let mut out = Vec::new();
    let Some(update) = params.get("update").or(Some(params)) else {
        return out;
    };
    let kind = update
        .get("sessionUpdate")
        .or_else(|| update.get("session_update"))
        .and_then(|v| v.as_str())
        .unwrap_or_default();

    match kind {
        "agent_message_chunk" => {
            if let Some(text) = extract_content_block_text(update.get("content")) {
                if !text.is_empty() {
                    out.push(ParsedAcpUpdate::MessageChunk(text));
                }
            }
        }
        "agent_message" => {
            if let Some(arr) = update.get("content").and_then(|v| v.as_array()) {
                let mut combined = String::new();
                for item in arr {
                    if let Some(t) = extract_content_block_text(Some(item)) {
                        combined.push_str(&t);
                    }
                }
                if !combined.is_empty() {
                    out.push(ParsedAcpUpdate::MessageChunk(combined));
                }
            }
        }
        "tool_call" | "tool_call_update" => {
            let id = update
                .get("toolCallId")
                .or_else(|| update.get("tool_call_id"))
                .and_then(|v| v.as_str())
                .unwrap_or("call")
                .to_string();
            let title = update
                .get("title")
                .or_else(|| update.get("name"))
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let status = update
                .get("status")
                .and_then(|v| v.as_str())
                .unwrap_or(if kind == "tool_call" { "pending" } else { "" })
                .to_string();
            if !title.is_empty() || !status.is_empty() {
                out.push(ParsedAcpUpdate::ToolEvent {
                    tool_call_id: id,
                    title,
                    status,
                });
            }
        }
        "plan" => {
            if let Some(entries) = update.get("entries").and_then(|v| v.as_array()) {
                let summary: Vec<String> = entries
                    .iter()
                    .take(5)
                    .filter_map(|e| e.get("content").and_then(|v| v.as_str()))
                    .map(|s| s.trim().to_string())
                    .filter(|s| !s.is_empty())
                    .collect();
                if !summary.is_empty() {
                    out.push(ParsedAcpUpdate::PlanSummary(summary.join(" → ")));
                }
            }
        }
        _ => {}
    }

    out
}

fn extract_content_block_text(block: Option<&Value>) -> Option<String> {
    let b = block?;
    if let Some(s) = b.as_str() {
        return Some(s.to_string());
    }
    let btype = b.get("type").and_then(|v| v.as_str()).unwrap_or("text");
    if btype == "text" {
        return b.get("text").and_then(|v| v.as_str()).map(|s| s.to_string());
    }
    None
}

enum IncomingRpc {
    Response {
        id: i64,
        result: Option<Value>,
        error: Option<Value>,
    },
    Notification {
        method: String,
        params: Value,
    },
    Request {
        id: Value,
        method: String,
        params: Value,
    },
    Eof,
}

fn now_epoch_ms_acp() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn parse_flexible_reset_timestamp_ms(val: &Value, now_epoch_ms: u64) -> Option<u64> {
    if let Some(raw) = val
        .as_u64()
        .or_else(|| val.as_i64().filter(|&n| n > 0).map(|n| n as u64))
    {
        let ms = if raw < 100_000_000_000 {
            raw.saturating_mul(1000)
        } else {
            raw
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
        if let Ok(raw) = trimmed.parse::<u64>() {
            let ms = if raw < 100_000_000_000 {
                raw.saturating_mul(1000)
            } else {
                raw
            };
            return (ms > now_epoch_ms).then_some(ms);
        }
    }
    None
}

fn parse_retry_delay_ms(key: &str, val: &Value) -> Option<u64> {
    let is_ms_key = key.ends_with("Ms") || key.ends_with("_ms");
    if is_ms_key {
        if let Some(ms) = val.as_u64() {
            return (ms > 0).then_some(ms);
        }
        if let Some(f) = val.as_f64() {
            return (f > 0.0).then_some(f.ceil() as u64);
        }
        if let Some(s) = val.as_str() {
            let clean = s.trim().trim_end_matches("ms").trim_end_matches("MS").trim();
            if let Ok(f) = clean.parse::<f64>() {
                return (f > 0.0).then_some(f.ceil() as u64);
            }
        }
        return None;
    }

    if let Some(secs) = val.as_f64() {
        return (secs > 0.0).then_some((secs * 1000.0).ceil() as u64);
    }
    if let Some(s) = val.as_str() {
        let trimmed = s.trim();
        let clean = trimmed
            .strip_suffix('s')
            .or_else(|| trimmed.strip_suffix('S'))
            .unwrap_or(trimmed)
            .trim();
        if let Ok(secs) = clean.parse::<f64>() {
            return (secs > 0.0).then_some((secs * 1000.0).ceil() as u64);
        }
    }
    None
}

fn extract_acp_usage_limits_payload(method: &str, params: &Value) -> Option<Value> {
    if method == "session/update" {
        let update = params.get("update").unwrap_or(params);
        let kind = update
            .get("sessionUpdate")
            .or_else(|| update.get("session_update"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        if matches!(kind, "usage_update" | "rate_limit_update" | "quota_update") {
            let has_limit_key = |obj: &Value| {
                obj.get("limits").is_some()
                    || obj.get("rateLimits").is_some()
                    || obj.get("rate_limits").is_some()
                    || obj.get("buckets").is_some()
                    || obj.get("quota").is_some()
            };
            if has_limit_key(update) || update.get("_meta").is_some_and(has_limit_key) {
                return Some(update.clone());
            }
        }
        return None;
    }
    if matches!(
        method,
        "session/rateLimits/updated" | "account/rateLimits/updated" | "usage/updated"
    ) {
        return Some(params.clone());
    }
    None
}

fn extract_reset_from_acp_limits_cache(
    cached: &Value,
    now_epoch_ms: u64,
) -> Option<(u64, bool, String)> {
    let mut entries: Vec<(&str, &Value)> = Vec::new();
    let mut roots: Vec<&Value> = vec![cached];
    if let Some(meta) = cached.get("_meta") {
        roots.push(meta);
    }
    for root in roots {
        for key in ["limits", "rateLimits", "rate_limits", "buckets"] {
            if let Some(v) = root.get(key) {
                if let Some(arr) = v.as_array() {
                    for item in arr {
                        entries.push((key, item));
                    }
                } else if let Some(obj) = v.as_object() {
                    for sub in ["primary", "secondary"] {
                        if let Some(sub_val) = obj.get(sub) {
                            entries.push((sub, sub_val));
                        }
                    }
                }
            }
        }
    }

    struct CachedLimitWindow {
        used_percent: f64,
        reset_at_ms: u64,
        is_weekly: bool,
        label: String,
    }

    let mut windows: Vec<CachedLimitWindow> = Vec::new();
    for (fallback_label, entry) in entries {
        if !entry.is_object() {
            continue;
        }
        let reset_at_ms = ["resetsAt", "resets_at", "resetAt", "reset_at", "resetTime", "reset_time"]
            .iter()
            .find_map(|k| entry.get(*k).and_then(|v| parse_flexible_reset_timestamp_ms(v, now_epoch_ms)));
        let Some(reset_at_ms) = reset_at_ms else {
            continue;
        };

        let used_percent = entry
            .get("usedPercent")
            .or_else(|| entry.get("used_percent"))
            .and_then(|v| v.as_f64())
            .or_else(|| {
                entry
                    .get("remainingFraction")
                    .or_else(|| entry.get("remaining_fraction"))
                    .and_then(|v| v.as_f64())
                    .map(|f| (1.0 - f) * 100.0)
            })
            .or_else(|| {
                entry
                    .get("remainingPercent")
                    .or_else(|| entry.get("remaining_percent"))
                    .and_then(|v| v.as_f64())
                    .map(|p| 100.0 - p)
            });
        let Some(used_percent) = used_percent else {
            continue;
        };

        let label = entry
            .get("id")
            .or_else(|| entry.get("name"))
            .or_else(|| entry.get("limitType"))
            .or_else(|| entry.get("limit_type"))
            .or_else(|| entry.get("window"))
            .and_then(|v| v.as_str())
            .unwrap_or(fallback_label)
            .to_string();
        let meta_lower = [
            entry.get("window").and_then(|v| v.as_str()).unwrap_or(""),
            entry.get("type").and_then(|v| v.as_str()).unwrap_or(""),
            entry.get("limitType").and_then(|v| v.as_str()).unwrap_or(""),
            entry.get("limit_type").and_then(|v| v.as_str()).unwrap_or(""),
            entry.get("id").and_then(|v| v.as_str()).unwrap_or(""),
            entry.get("name").and_then(|v| v.as_str()).unwrap_or(""),
        ]
        .join(" ")
        .to_ascii_lowercase();
        let is_weekly = entry
            .get("windowDurationMins")
            .or_else(|| entry.get("window_duration_mins"))
            .and_then(|v| v.as_u64())
            .is_some_and(|m| m >= 1440)
            || meta_lower.contains("week")
            || meta_lower.contains("7d")
            || meta_lower.contains("monthly");

        windows.push(CachedLimitWindow {
            used_percent,
            reset_at_ms,
            is_weekly,
            label,
        });
    }

    let exhausted: Vec<&CachedLimitWindow> =
        windows.iter().filter(|w| w.used_percent >= 99.0).collect();
    let chosen = if !exhausted.is_empty() {
        exhausted.into_iter().max_by_key(|w| w.reset_at_ms)
    } else {
        windows
            .iter()
            .filter(|w| w.used_percent >= 90.0)
            .max_by(|a, b| {
                a.used_percent
                    .partial_cmp(&b.used_percent)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| a.reset_at_ms.cmp(&b.reset_at_ms))
            })
    }?;

    Some((chosen.reset_at_ms, chosen.is_weekly, chosen.label.clone()))
}

pub fn extract_acp_quota_hint(
    err_val: &Value,
    cached_usage_limits: Option<&Value>,
    now_epoch_ms: u64,
) -> Option<StructuredQuotaHint> {
    let mut candidates: Vec<&Value> = Vec::new();
    if let Some(d) = err_val.get("data") {
        candidates.push(d);
        if let Some(m) = d.get("_meta") {
            candidates.push(m);
        }
    }
    if let Some(m) = err_val.get("_meta") {
        candidates.push(m);
    }
    candidates.push(err_val);

    let mut is_429 = false;
    let mut structured_type_hit = false;
    let mut is_weekly_cap = false;
    let mut reset_at_ms: Option<u64> = None;
    let mut reset_source: Option<String> = None;

    const TYPE_SIGNALS: &[&str] = &[
        "ratelimit",
        "rate_limit",
        "usagelimit",
        "usage_limit",
        "quota",
        "resource_exhausted",
        "too_many_requests",
    ];
    const ABS_KEYS: &[&str] = &[
        "resetsAt",
        "resets_at",
        "resetAt",
        "reset_at",
        "resetTime",
        "reset_time",
    ];
    const DELAY_KEYS: &[&str] = &[
        "retryAfterMs",
        "retry_after_ms",
        "retryAfterSeconds",
        "retry_after_seconds",
        "retryAfter",
        "retry_after",
        "retryDelay",
        "retry_delay",
    ];

    for obj in &candidates {
        for sk in ["statusCode", "status_code", "httpStatus", "status"] {
            if obj.get(sk).and_then(|v| v.as_i64()) == Some(429) {
                is_429 = true;
            }
        }
        for tk in ["errorName", "errorType", "type", "limitType", "limit_type", "reason", "code"] {
            if let Some(s) = obj.get(tk).and_then(|v| v.as_str()) {
                let lower = s.to_ascii_lowercase();
                if TYPE_SIGNALS.iter().any(|sig| lower.contains(sig)) {
                    structured_type_hit = true;
                }
                if (tk == "limitType" || tk == "limit_type")
                    && (lower.contains("week") || lower.contains("7d") || lower.contains("monthly"))
                {
                    is_weekly_cap = true;
                }
            }
        }
        if let Some(w) = obj.get("window").and_then(|v| v.as_str()) {
            let lower = w.to_ascii_lowercase();
            if lower.contains("week") || lower.contains("7d") || lower.contains("monthly") {
                is_weekly_cap = true;
            }
        }
        if reset_at_ms.is_none() {
            for k in ABS_KEYS {
                if let Some(ms) = obj
                    .get(*k)
                    .and_then(|v| parse_flexible_reset_timestamp_ms(v, now_epoch_ms))
                {
                    reset_at_ms = Some(ms);
                    reset_source = Some(format!("ACP error.data.{}", k));
                    break;
                }
            }
        }
        if reset_at_ms.is_none() {
            for k in DELAY_KEYS {
                if let Some(delay_ms) = obj.get(*k).and_then(|v| parse_retry_delay_ms(k, v)) {
                    reset_at_ms = Some(now_epoch_ms.saturating_add(delay_ms));
                    reset_source = Some(format!("ACP error.data.{}", k));
                    break;
                }
            }
        }
    }

    let msg_text = err_val
        .get("message")
        .or_else(|| err_val.get("data").and_then(|d| d.get("message")))
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    let msg_quota_hit = [
        "usage limit",
        "rate limit",
        "rate_limit",
        "too many requests",
        "quota",
        "resource_exhausted",
        "hit your limit",
        "429",
    ]
    .iter()
    .any(|sig| msg_text.contains(sig));

    let err_code_is_server = err_val
        .get("code")
        .and_then(|v| v.as_i64())
        .is_some_and(|c| (-32099..=-32000).contains(&c));

    let confirmed_quota_error = is_429
        || structured_type_hit
        || (reset_at_ms.is_some() && (err_code_is_server || msg_quota_hit));

    if !confirmed_quota_error && !msg_quota_hit {
        return None;
    }

    if reset_at_ms.is_none() {
        if let Some((cached_ms, cached_weekly, cached_label)) =
            cached_usage_limits.and_then(|c| extract_reset_from_acp_limits_cache(c, now_epoch_ms))
        {
            reset_at_ms = Some(cached_ms);
            is_weekly_cap = is_weekly_cap || cached_weekly;
            reset_source = Some(format!("ACP usage_update 缓存 ({})", cached_label));
        }
    }

    Some(StructuredQuotaHint {
        reset_at_ms,
        is_weekly_cap,
        source: reset_source.unwrap_or_else(|| "ACP 限流错误".to_string()),
        confirmed_quota_error,
    })
}

/// Persistent bidirectional ACP client over stdio JSON-RPC 2.0.
/// Keeps one warm subprocess alive across multi-turn supervised loops or mid-turn steers.
pub struct AcpSessionClient {
    child: Child,
    pid: u32,
    stdin: Arc<Mutex<Option<ChildStdin>>>,
    rx: mpsc::Receiver<IncomingRpc>,
    next_id: AtomicI64,
    pub session_id: String,
    pub resumed: bool,
    pub load_session_supported: bool,
    pub resume_session_supported: bool,
    pub image_prompt_supported: bool,
    pub resume_fallback_reason: Option<String>,
    last_usage_limits: Option<Value>,
    closed: bool,
}

impl AcpSessionClient {
    pub fn connect(
        spec: &AcpLaunchSpec,
        working_dir: &Path,
        desired_model: &str,
        readonly_mode: bool,
        resume_session_id: Option<&str>,
        pid_slot: &Arc<Mutex<Option<u32>>>,
    ) -> Result<Self, String> {
        let mut cmd = Command::new(&spec.program);
        cmd.args(&spec.args)
            .current_dir(working_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());

        #[cfg(target_os = "windows")]
        {
            cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = cmd
            .spawn()
            .map_err(|e| format!("启动 ACP 进程失败 ({}): {}", spec.program, e))?;
        let pid = child.id();
        if let Ok(mut g) = pid_slot.lock() {
            *g = Some(pid);
        }

        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| "ACP 进程缺少 stdin 管道".to_string())?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "ACP 进程缺少 stdout 管道".to_string())?;

        let (tx, rx) = mpsc::channel::<IncomingRpc>();
        thread::spawn(move || {
            let mut reader = BufReader::new(stdout);
            let mut raw = Vec::with_capacity(8192);
            loop {
                raw.clear();
                match reader.read_until(b'\n', &mut raw) {
                    Ok(0) => {
                        let _ = tx.send(IncomingRpc::Eof);
                        break;
                    }
                    Ok(_) => {
                        let line = String::from_utf8_lossy(&raw).trim().to_string();
                        if !line.starts_with('{') {
                            continue;
                        }
                        let Ok(val) = serde_json::from_str::<Value>(&line) else {
                            continue;
                        };
                        let method = val.get("method").and_then(|v| v.as_str()).map(|s| s.to_string());
                        let id_val = val.get("id").cloned();

                        if let Some(m) = method {
                            let params = val.get("params").cloned().unwrap_or(Value::Null);
                            if let Some(req_id) = id_val {
                                let _ = tx.send(IncomingRpc::Request {
                                    id: req_id,
                                    method: m,
                                    params,
                                });
                            } else {
                                let _ = tx.send(IncomingRpc::Notification { method: m, params });
                            }
                        } else if let Some(num_id) = id_val.and_then(|v| v.as_i64()) {
                            let _ = tx.send(IncomingRpc::Response {
                                id: num_id,
                                result: val.get("result").cloned(),
                                error: val.get("error").cloned(),
                            });
                        }
                    }
                    Err(_) => {
                        let _ = tx.send(IncomingRpc::Eof);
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
            session_id: String::new(),
            resumed: false,
            load_session_supported: false,
            resume_session_supported: false,
            image_prompt_supported: false,
            resume_fallback_reason: None,
            last_usage_limits: None,
            closed: false,
        };

        // 1. Handshake: initialize
        let init_res = client.call_simple(
            "initialize",
            json!({
                "protocolVersion": 1,
                "clientCapabilities": {},
                "clientInfo": { "name": "megacook", "version": "0.1.0" }
            }),
            Duration::from_secs(ACP_HANDSHAKE_TIMEOUT_SECS),
        )?;
        let (load_supported, resume_supported) = parse_session_resume_capabilities(&init_res);
        client.load_session_supported = load_supported;
        client.resume_session_supported = resume_supported;
        client.image_prompt_supported = parse_image_prompt_capability(&init_res);

        let session_cwd = working_dir.to_string_lossy().to_string();

        // 2. Open or resume/load session
        let mut session_res: Option<Value> = None;
        if let Some(sid) = resume_session_id.map(|s| s.trim()).filter(|s| !s.is_empty()) {
            let mut failures: Vec<String> = Vec::new();
            let params = json!({
                "sessionId": sid,
                "cwd": session_cwd,
                "mcpServers": []
            });

            // Prefer `session/resume` when advertised: it restores context silently without replaying
            // the entire historical transcript back over stdio.
            if client.resume_session_supported {
                match client.call_simple(
                    "session/resume",
                    params.clone(),
                    Duration::from_secs(ACP_HANDSHAKE_TIMEOUT_SECS),
                ) {
                    Ok(resumed_val) => {
                        client.session_id = resumed_val
                            .get("sessionId")
                            .or_else(|| resumed_val.get("session_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(sid)
                            .to_string();
                        client.resumed = true;
                        session_res = Some(resumed_val);
                    }
                    Err(err) => failures.push(err),
                }
            }

            if session_res.is_none() && client.load_session_supported {
                match client.call_simple(
                    "session/load",
                    params,
                    Duration::from_secs(ACP_SESSION_LOAD_TIMEOUT_SECS),
                ) {
                    Ok(loaded) => {
                        client.session_id = loaded
                            .get("sessionId")
                            .or_else(|| loaded.get("session_id"))
                            .and_then(|v| v.as_str())
                            .unwrap_or(sid)
                            .to_string();
                        client.resumed = true;
                        session_res = Some(loaded);
                    }
                    Err(err) => failures.push(err),
                }
            }

            if session_res.is_none() {
                client.resume_fallback_reason = if failures.is_empty() {
                    Some("ACP 服务端未声明 loadSession / sessionCapabilities.resume 能力".into())
                } else {
                    Some(failures.join("; "))
                };
            }
        }

        if session_res.is_none() {
            let created = client.call_simple(
                "session/new",
                json!({
                    "cwd": session_cwd,
                    "mcpServers": []
                }),
                Duration::from_secs(ACP_HANDSHAKE_TIMEOUT_SECS),
            )?;
            let sid = created
                .get("sessionId")
                .or_else(|| created.get("session_id"))
                .and_then(|v| v.as_str())
                .ok_or_else(|| "ACP session/new 响应缺少 sessionId".to_string())?;
            client.session_id = sid.to_string();
            client.resumed = false;
            session_res = Some(created);
        }

        let session_info = session_res.unwrap_or(Value::Null);

        // 3. Apply desired model via session/set_config_option (with fallback to session/set_model)
        let trimmed_model = desired_model.trim();
        if !trimmed_model.is_empty() {
            let (available_models, current_model) = parse_acp_session_models(&session_info);
            let matched_id = available_models
                .iter()
                .find(|m| m.id == trimmed_model || m.name == trimmed_model)
                .map(|m| m.id.clone())
                .unwrap_or_else(|| trimmed_model.to_string());
            if current_model.as_deref() != Some(matched_id.as_str()) {
                let model_config_id = find_config_option_id(&session_info, "model")
                    .unwrap_or_else(|| "model".to_string());
                let applied = client
                    .call_simple(
                        "session/set_config_option",
                        json!({
                            "sessionId": client.session_id,
                            "configId": model_config_id,
                            "value": matched_id
                        }),
                        Duration::from_secs(8),
                    )
                    .is_ok();
                if !applied {
                    let _ = client.call_simple(
                        "session/set_model",
                        json!({
                            "sessionId": client.session_id,
                            "modelId": matched_id
                        }),
                        Duration::from_secs(8),
                    );
                }
            }
        }

        // 4. Apply read-only mode (ask / plan) for Supervisor invocations when supported
        if readonly_mode {
            if let Some(ro_mode) = pick_readonly_mode_id(&session_info) {
                let mode_cfg_id = find_config_option_id(&session_info, "mode");
                let applied = if let Some(cfg_id) = mode_cfg_id {
                    client
                        .call_simple(
                            "session/set_config_option",
                            json!({
                                "sessionId": client.session_id,
                                "configId": cfg_id,
                                "value": ro_mode
                            }),
                            Duration::from_secs(8),
                        )
                        .is_ok()
                } else {
                    false
                };
                if !applied {
                    let _ = client.call_simple(
                        "session/set_mode",
                        json!({
                            "sessionId": client.session_id,
                            "modeId": ro_mode
                        }),
                        Duration::from_secs(8),
                    );
                }
            }
        }

        Ok(client)
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn send_cancel(&self) {
        let notif = json!({
            "jsonrpc": "2.0",
            "method": "session/cancel",
            "params": {
                "sessionId": self.session_id
            }
        });
        let _ = self.write_json(&notif);
    }

    /// Executes a single `session/prompt` turn on the persistent ACP connection, handling:
    /// - real-time `session/update` streaming into `on_log(stream, line)`
    /// - real-time `session/request_permission` evaluation via `PermissionGuard`
    /// - anomaly detection with graceful `session/cancel`
    /// - external `cancel_flag` and live mid-turn `steer_rx` interruption
    pub fn run_prompt_turn<F>(
        &mut self,
        prompt: &str,
        image_paths: &[String],
        policy: &AcpPermissionPolicy,
        cancel_flag: &Arc<AtomicBool>,
        steer_rx: Option<&mpsc::Receiver<SteerPayload>>,
        mut on_log: F,
    ) -> AcpTurnResult
    where
        F: FnMut(&'static str, String),
    {
        let prompt_blocks = build_acp_prompt_blocks(prompt, image_paths, self.image_prompt_supported);
        let req_id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let req = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": "session/prompt",
            "params": {
                "sessionId": self.session_id,
                "prompt": prompt_blocks
            }
        });
        if let Err(err) = self.write_json(&req) {
            return AcpTurnResult {
                stop_kind: AcpTurnStopKind::Failed(format!("发送 ACP prompt 失败: {}", err)),
                stdout_lines: Vec::new(),
                denied_permissions: 0,
                steer_message: None,
                quota_hint: None,
            };
        }

        let mut stdout_lines: Vec<String> = Vec::new();
        let mut chunk_buf = String::new();
        let mut tool_titles: HashMap<String, String> = HashMap::new();
        let mut anomaly = AnomalyTracker::default();
        let mut denied_permissions: u32 = 0;

        let mut cancel_sent_at: Option<Instant> = None;
        let mut pending_steer: Option<String> = None;
        let mut guard_reason: Option<String> = None;

        loop {
            // Check external cancel flag
            if cancel_flag.load(Ordering::SeqCst) && cancel_sent_at.is_none() {
                on_log("system", "■ 收到停止信号，正在通过 ACP session/cancel 优雅终止回合…".into());
                self.send_cancel();
                cancel_sent_at = Some(Instant::now());
            }

            // Check live mid-turn Steer request from human
            if pending_steer.is_none() && cancel_sent_at.is_none() {
                if let Some(srx) = steer_rx {
                    if let Ok(payload) = srx.try_recv() {
                        let base = payload.message.trim().to_string();
                        let combined = append_image_paths_to_prompt(&base, &payload.image_paths);
                        if !combined.trim().is_empty() {
                            on_log(
                                "system",
                                format!("⚡ [ACP 中途插话] 正在优雅暂停当前回合以注入新指令: {}", combined),
                            );
                            pending_steer = Some(combined);
                            self.send_cancel();
                            cancel_sent_at = Some(Instant::now());
                        }
                    }
                }
            }

            // Enforce grace deadline after sending session/cancel
            if let Some(sent_at) = cancel_sent_at {
                if sent_at.elapsed() >= Duration::from_millis(ACP_CANCEL_GRACE_MS) {
                    flush_chunk_buf(&mut chunk_buf, &mut stdout_lines, &mut on_log);
                    let stop_kind = if let Some(reason) = guard_reason {
                        AcpTurnStopKind::GuardInterrupted(reason)
                    } else if pending_steer.is_some() {
                        AcpTurnStopKind::Steered
                    } else {
                        AcpTurnStopKind::Cancelled
                    };
                    return AcpTurnResult {
                        stop_kind,
                        stdout_lines,
                        denied_permissions,
                        steer_message: pending_steer,
                        quota_hint: None,
                    };
                }
            }

            match self.rx.recv_timeout(Duration::from_millis(100)) {
                Ok(IncomingRpc::Notification { method, params }) => {
                    if let Some(lim) = extract_acp_usage_limits_payload(&method, &params) {
                        self.last_usage_limits = Some(lim);
                    }
                    if method == "session/update" {
                        for evt in parse_acp_session_update(&params) {
                            match evt {
                                ParsedAcpUpdate::MessageChunk(chunk) => {
                                    chunk_buf.push_str(&chunk);
                                    while let Some(nl_idx) = chunk_buf.find('\n') {
                                        let line = chunk_buf[..nl_idx].trim_end_matches('\r').to_string();
                                        chunk_buf.drain(..=nl_idx);
                                        stdout_lines.push(line.clone());
                                        on_log("stdout", line);
                                    }
                                }
                                ParsedAcpUpdate::ToolEvent {
                                    tool_call_id,
                                    title,
                                    status,
                                } => {
                                    flush_chunk_buf(&mut chunk_buf, &mut stdout_lines, &mut on_log);
                                    if !title.is_empty() {
                                        tool_titles.insert(tool_call_id.clone(), title.clone());
                                    }
                                    let display_title = tool_titles
                                        .get(&tool_call_id)
                                        .cloned()
                                        .unwrap_or_else(|| tool_call_id.clone());
                                    if status == "completed" || status == "failed" || status == "error" || !title.is_empty() {
                                        let icon = match status.as_str() {
                                            "completed" => "✓",
                                            "failed" | "error" => "✗",
                                            _ => "•",
                                        };
                                        let suffix = if status.is_empty() {
                                            String::new()
                                        } else {
                                            format!(" ({})", status)
                                        };
                                        on_log(
                                            if status == "failed" || status == "error" {
                                                "stderr"
                                            } else {
                                                "system"
                                            },
                                            format!("{} [tool] {}{}", icon, display_title, suffix),
                                        );
                                    }
                                    if cancel_sent_at.is_none() {
                                        if let Some(reason) = anomaly.record_tool_status(&display_title, &status) {
                                            on_log("stderr", format!("⛔ [ACP 异常检测] {}", reason));
                                            guard_reason = Some(reason);
                                            self.send_cancel();
                                            cancel_sent_at = Some(Instant::now());
                                        }
                                    }
                                }
                                ParsedAcpUpdate::PlanSummary(plan_text) => {
                                    on_log("system", format!("▸ [plan] {}", plan_text));
                                }
                            }
                        }
                    }
                }
                Ok(IncomingRpc::Request { id, method, params }) => {
                    if method == "session/request_permission" {
                        // If already cancelling, reply cancelled immediately
                        if cancel_sent_at.is_some() {
                            let _ = self.respond_permission_cancelled(id);
                            continue;
                        }
                        match evaluate_permission_request(&params, policy) {
                            AcpPermissionDecision::Allow { reason } => {
                                anomaly.record_permission_allow();
                                if let Some(opt_id) = select_permission_option_id(&params, true) {
                                    let _ = self.respond_permission_selected(id, &opt_id);
                                    on_log("system", format!("✓ [ACP 权限放行] {}", reason));
                                } else {
                                    let _ = self.respond_permission_cancelled(id);
                                }
                            }
                            AcpPermissionDecision::Deny { reason } => {
                                denied_permissions += 1;
                                if let Some(opt_id) = select_permission_option_id(&params, false) {
                                    let _ = self.respond_permission_selected(id, &opt_id);
                                } else {
                                    let _ = self.respond_permission_cancelled(id);
                                }
                                on_log("stderr", format!("⛔ [ACP 权限拦截] {}", reason));
                                if let Some(trip_reason) = anomaly.record_permission_denial(&reason) {
                                    on_log("stderr", format!("⛔ [ACP 安全熔断] {}", trip_reason));
                                    guard_reason = Some(trip_reason);
                                    self.send_cancel();
                                    cancel_sent_at = Some(Instant::now());
                                }
                            }
                        }
                    } else {
                        // Unsupported client callback method: return standard JSON-RPC method-not-found
                        let _ = self.write_json(&json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "error": {
                                "code": -32601,
                                "message": format!("Unsupported client method: {}", method)
                            }
                        }));
                    }
                }
                Ok(IncomingRpc::Response { id, result, error }) if id == req_id => {
                    flush_chunk_buf(&mut chunk_buf, &mut stdout_lines, &mut on_log);
                    if let Some(reason) = guard_reason {
                        return AcpTurnResult {
                            stop_kind: AcpTurnStopKind::GuardInterrupted(reason),
                            stdout_lines,
                            denied_permissions,
                            steer_message: None,
                            quota_hint: None,
                        };
                    }
                    if pending_steer.is_some() {
                        return AcpTurnResult {
                            stop_kind: AcpTurnStopKind::Steered,
                            stdout_lines,
                            denied_permissions,
                            steer_message: pending_steer,
                            quota_hint: None,
                        };
                    }
                    if cancel_flag.load(Ordering::SeqCst) {
                        return AcpTurnResult {
                            stop_kind: AcpTurnStopKind::Cancelled,
                            stdout_lines,
                            denied_permissions,
                            steer_message: None,
                            quota_hint: None,
                        };
                    }
                    if let Some(err_val) = error {
                        let msg = err_val
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("ACP prompt 返回错误")
                            .to_string();
                        let quota_hint = extract_acp_quota_hint(
                            &err_val,
                            self.last_usage_limits.as_ref(),
                            now_epoch_ms_acp(),
                        );
                        if let Some(ref hint) = quota_hint {
                            if hint.reset_at_ms.is_some() {
                                on_log(
                                    "system",
                                    format!("ℹ 已通过 {} 获取精确重置时间戳", hint.source),
                                );
                            }
                        }
                        return AcpTurnResult {
                            stop_kind: AcpTurnStopKind::Failed(msg),
                            stdout_lines,
                            denied_permissions,
                            steer_message: None,
                            quota_hint,
                        };
                    }
                    let stop_reason = result
                        .as_ref()
                        .and_then(|r| r.get("stopReason").or_else(|| r.get("stop_reason")))
                        .and_then(|v| v.as_str())
                        .unwrap_or("end_turn");
                    let stop_kind = match stop_reason {
                        "cancelled" => AcpTurnStopKind::Cancelled,
                        "refusal" => AcpTurnStopKind::Failed("Agent 拒绝了该请求 (refusal)".into()),
                        _ => AcpTurnStopKind::EndTurn,
                    };
                    return AcpTurnResult {
                        stop_kind,
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
                Ok(IncomingRpc::Response { .. }) => {}
                Ok(IncomingRpc::Eof) => {
                    flush_chunk_buf(&mut chunk_buf, &mut stdout_lines, &mut on_log);
                    let stop_kind = if cancel_flag.load(Ordering::SeqCst) {
                        AcpTurnStopKind::Cancelled
                    } else if let Some(reason) = guard_reason {
                        AcpTurnStopKind::GuardInterrupted(reason)
                    } else {
                        AcpTurnStopKind::Failed("ACP 子进程意外退出 (EOF)".into())
                    };
                    return AcpTurnResult {
                        stop_kind,
                        stdout_lines,
                        denied_permissions,
                        steer_message: pending_steer,
                        quota_hint: None,
                    };
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    flush_chunk_buf(&mut chunk_buf, &mut stdout_lines, &mut on_log);
                    return AcpTurnResult {
                        stop_kind: AcpTurnStopKind::Failed("ACP 读取通道中断".into()),
                        stdout_lines,
                        denied_permissions,
                        steer_message: None,
                        quota_hint: None,
                    };
                }
            }
        }
    }

    fn shutdown_child_gracefully(&mut self) {
        if let Ok(mut g) = self.stdin.lock() {
            *g = None;
        }
        // Allow the ACP subprocess a brief grace period to flush session state on stdin EOF
        // before forcefully terminating the process tree.
        let grace_deadline = Instant::now() + Duration::from_millis(ACP_GRACEFUL_CLOSE_MS);
        let mut exited_cleanly = false;
        while Instant::now() < grace_deadline {
            match self.child.try_wait() {
                Ok(Some(_)) => {
                    exited_cleanly = true;
                    break;
                }
                Ok(None) => thread::sleep(Duration::from_millis(25)),
                Err(_) => break,
            }
        }
        if !exited_cleanly {
            kill_process_tree(self.pid);
            let _ = self.child.wait();
        }
    }

    pub fn close(&mut self, pid_slot: &Arc<Mutex<Option<u32>>>) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.shutdown_child_gracefully();
        if let Ok(mut g) = pid_slot.lock() {
            if *g == Some(self.pid) {
                *g = None;
            }
        }
    }

    fn call_simple(&mut self, method: &str, params: Value, timeout: Duration) -> Result<Value, String> {
        let req_id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let payload = json!({
            "jsonrpc": "2.0",
            "id": req_id,
            "method": method,
            "params": params
        });
        self.write_json(&payload)?;

        let deadline = Instant::now() + timeout;
        loop {
            let now = Instant::now();
            if now >= deadline {
                return Err(format!("ACP {} 超时 ({}s)", method, timeout.as_secs()));
            }
            let wait = (deadline - now).min(Duration::from_millis(200));
            match self.rx.recv_timeout(wait) {
                Ok(IncomingRpc::Response { id, result, error }) if id == req_id => {
                    if let Some(err) = error {
                        let msg = err
                            .get("message")
                            .and_then(|v| v.as_str())
                            .unwrap_or("unknown error");
                        return Err(format!("ACP {} 错误: {}", method, msg));
                    }
                    return Ok(result.unwrap_or(Value::Null));
                }
                Ok(IncomingRpc::Response { .. }) | Ok(IncomingRpc::Notification { .. }) => {}
                Ok(IncomingRpc::Request { id, .. }) => {
                    let _ = self.respond_permission_cancelled(id);
                }
                Ok(IncomingRpc::Eof) | Err(mpsc::RecvTimeoutError::Disconnected) => {
                    return Err(format!("ACP {} 期间子进程退出", method));
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
            }
        }
    }

    fn respond_permission_selected(&self, id: Value, option_id: &str) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "outcome": {
                    "outcome": "selected",
                    "optionId": option_id
                }
            }
        }))
    }

    fn respond_permission_cancelled(&self, id: Value) -> Result<(), String> {
        self.write_json(&json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": {
                "outcome": {
                    "outcome": "cancelled"
                }
            }
        }))
    }

    fn write_json(&self, val: &Value) -> Result<(), String> {
        let mut guard = self
            .stdin
            .lock()
            .map_err(|_| "ACP stdin 锁异常".to_string())?;
        let Some(stdin) = guard.as_mut() else {
            return Err("ACP stdin 已关闭".into());
        };
        writeln!(stdin, "{}", val).map_err(|e| format!("写入 ACP stdin 失败: {}", e))?;
        stdin
            .flush()
            .map_err(|e| format!("刷新 ACP stdin 失败: {}", e))
    }
}

impl Drop for AcpSessionClient {
    fn drop(&mut self) {
        if !self.closed {
            self.closed = true;
            self.shutdown_child_gracefully();
        }
    }
}

fn flush_chunk_buf<F>(chunk_buf: &mut String, stdout_lines: &mut Vec<String>, on_log: &mut F)
where
    F: FnMut(&'static str, String),
{
    if !chunk_buf.is_empty() {
        let tail = std::mem::take(chunk_buf);
        for line in tail.lines() {
            let s = line.trim_end_matches('\r').to_string();
            stdout_lines.push(s.clone());
            on_log("stdout", s);
        }
    }
}

fn parse_image_prompt_capability(init_res: &Value) -> bool {
    let caps = init_res
        .get("agentCapabilities")
        .or_else(|| init_res.get("agent_capabilities"));
    caps.and_then(|c| {
        c.get("promptCapabilities")
            .or_else(|| c.get("prompt_capabilities"))
    })
    .and_then(|pc| pc.get("image"))
    .and_then(|v| v.as_bool())
    .unwrap_or(false)
}

fn build_acp_prompt_blocks(
    prompt: &str,
    image_paths: &[String],
    image_prompt_supported: bool,
) -> Vec<Value> {
    if image_paths.is_empty() {
        return vec![json!({ "type": "text", "text": prompt })];
    }
    if !image_prompt_supported {
        let effective = append_image_paths_to_prompt(prompt, image_paths);
        return vec![json!({ "type": "text", "text": effective })];
    }

    let mut image_blocks: Vec<Value> = Vec::new();
    let mut fallback_paths: Vec<String> = Vec::new();
    for raw_path in image_paths {
        let trimmed = raw_path.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = Path::new(trimmed);
        let ok_size = std::fs::metadata(path)
            .map(|m| m.is_file() && m.len() <= ACP_MAX_INLINE_IMAGE_BYTES)
            .unwrap_or(false);
        if ok_size {
            if let Ok(bytes) = std::fs::read(path) {
                let ext = path
                    .extension()
                    .and_then(|e| e.to_str())
                    .unwrap_or("png");
                let mime = mime_for_image_ext(ext);
                image_blocks.push(json!({
                    "type": "image",
                    "mimeType": mime,
                    "data": base64_encode(&bytes)
                }));
                continue;
            }
        }
        fallback_paths.push(trimmed.to_string());
    }

    let text = if fallback_paths.is_empty() {
        prompt.to_string()
    } else {
        append_image_paths_to_prompt(prompt, &fallback_paths)
    };
    let mut blocks = Vec::with_capacity(1 + image_blocks.len());
    blocks.push(json!({ "type": "text", "text": text }));
    blocks.extend(image_blocks);
    blocks
}

fn parse_session_resume_capabilities(init_res: &Value) -> (bool, bool) {
    let caps = init_res
        .get("agentCapabilities")
        .or_else(|| init_res.get("agent_capabilities"));
    let load_supported = caps
        .and_then(|c| c.get("loadSession").or_else(|| c.get("load_session")))
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let resume_supported = caps
        .and_then(|c| {
            c.get("sessionCapabilities")
                .or_else(|| c.get("session_capabilities"))
        })
        .and_then(|sc| sc.get("resume"))
        .map(|v| !v.is_null() && v.as_bool() != Some(false))
        .unwrap_or(false);
    (load_supported, resume_supported)
}

fn find_config_option_id(session_res: &Value, category: &str) -> Option<String> {
    let opts = session_res
        .get("configOptions")
        .or_else(|| session_res.get("config_options"))
        .and_then(|v| v.as_array())?;
    for opt in opts {
        let id = opt
            .get("id")
            .or_else(|| opt.get("configId"))
            .and_then(|v| v.as_str())
            .unwrap_or_default();
        let cat = opt.get("category").and_then(|v| v.as_str()).unwrap_or_default();
        if id == category || cat == category {
            return Some(id.to_string());
        }
    }
    None
}

fn pick_readonly_mode_id(session_res: &Value) -> Option<String> {
    let mut candidates: Vec<String> = Vec::new();
    if let Some(modes) = session_res
        .get("modes")
        .and_then(|m| m.get("availableModes"))
        .and_then(|v| v.as_array())
    {
        for m in modes {
            if let Some(id) = m.get("id").and_then(|v| v.as_str()) {
                candidates.push(id.to_string());
            }
        }
    }
    if let Some(opts) = session_res
        .get("configOptions")
        .or_else(|| session_res.get("config_options"))
        .and_then(|v| v.as_array())
    {
        for opt in opts {
            let cat = opt.get("category").and_then(|v| v.as_str()).unwrap_or_default();
            let id = opt.get("id").and_then(|v| v.as_str()).unwrap_or_default();
            if cat == "mode" || id == "mode" {
                if let Some(entries) = opt.get("options").and_then(|v| v.as_array()) {
                    for e in entries {
                        if let Some(val) = e.get("value").and_then(|v| v.as_str()) {
                            candidates.push(val.to_string());
                        }
                    }
                }
            }
        }
    }
    for pref in ["ask", "plan", "read-only", "readonly"] {
        if let Some(found) = candidates
            .iter()
            .find(|c| c.eq_ignore_ascii_case(pref))
        {
            return Some(found.clone());
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_policy(readonly_mode: bool) -> AcpPermissionPolicy {
        AcpPermissionPolicy::for_workspace(
            PathBuf::from(r"D:\Workspace\DemoProject"),
            readonly_mode,
            vec!["/unrealengine/".into(), "/engine/source/".into()],
        )
    }

    #[test]
    fn permission_guard_allows_safe_workspace_reads_and_edits() {
        let policy = test_policy(false);
        let edit_req = json!({
            "title": "Edit TypeScript file",
            "toolCall": {
                "kind": "edit",
                "title": "Edit App.ts",
                "locations": [{ "path": "D:\\Workspace\\DemoProject\\TypeScript\\Core\\App.ts" }]
            }
        });
        assert!(matches!(
            evaluate_permission_request(&edit_req, &policy),
            AcpPermissionDecision::Allow { .. }
        ));

        let build_ts_req = json!({
            "title": "Run npm build",
            "subject": {
                "type": "command",
                "command": "npm run build",
                "cwd": "D:\\Workspace\\DemoProject\\TypeScript"
            }
        });
        assert!(matches!(
            evaluate_permission_request(&build_ts_req, &policy),
            AcpPermissionDecision::Allow { .. }
        ));
    }

    #[test]
    fn permission_guard_blocks_engine_edits_cpp_builds_and_destructive_commands() {
        let policy = test_policy(false);

        let engine_edit = json!({
            "title": "Edit engine file",
            "toolCall": {
                "kind": "edit",
                "locations": [{ "path": "D:\\UnrealEngine\\Engine\\Source\\Runtime\\Core\\Public\\Core.h" }]
            }
        });
        assert!(matches!(
            evaluate_permission_request(&engine_edit, &policy),
            AcpPermissionDecision::Deny { .. }
        ));

        let cpp_compile = json!({
            "title": "Compile C++",
            "subject": {
                "type": "command",
                "command": "UnrealBuildTool.exe DemoEditor Win64 Development",
                "cwd": "D:\\Workspace\\DemoProject"
            }
        });
        assert!(matches!(
            evaluate_permission_request(&cpp_compile, &policy),
            AcpPermissionDecision::Deny { .. }
        ));

        let git_reset = json!({
            "title": "Reset git",
            "subject": {
                "type": "command",
                "command": "git reset --hard HEAD~3",
                "cwd": "D:\\Workspace\\DemoProject"
            }
        });
        assert!(matches!(
            evaluate_permission_request(&git_reset, &policy),
            AcpPermissionDecision::Deny { .. }
        ));

        let outside_write = json!({
            "title": "Write external file",
            "toolCall": {
                "kind": "edit",
                "locations": [{ "path": "C:\\Windows\\System32\\evil.txt" }]
            }
        });
        assert!(matches!(
            evaluate_permission_request(&outside_write, &policy),
            AcpPermissionDecision::Deny { .. }
        ));
    }

    #[test]
    fn permission_guard_enforces_readonly_mode_for_supervisor() {
        let ro_policy = test_policy(true);
        let read_req = json!({
            "title": "Read file",
            "toolCall": { "kind": "read", "name": "read_file" }
        });
        assert!(matches!(
            evaluate_permission_request(&read_req, &ro_policy),
            AcpPermissionDecision::Allow { .. }
        ));

        let edit_req = json!({
            "title": "Edit file",
            "toolCall": { "kind": "edit", "name": "write_file" }
        });
        assert!(matches!(
            evaluate_permission_request(&edit_req, &ro_policy),
            AcpPermissionDecision::Deny { .. }
        ));
    }

    #[test]
    fn anomaly_tracker_trips_on_repeated_errors_and_denials_and_resets_on_success() {
        let mut tracker = AnomalyTracker::default();
        for _ in 0..4 {
            assert!(tracker.record_tool_status("npm build", "failed").is_none());
        }
        assert!(tracker.record_tool_status("npm build", "failed").is_some());

        // Reset on success
        assert!(tracker.record_tool_status("npm build", "completed").is_none());
        assert!(tracker.record_tool_status("npm build", "failed").is_none());

        assert!(tracker.record_permission_denial("engine").is_none());
        assert!(tracker.record_permission_denial("engine").is_none());
        assert!(tracker.record_permission_denial("engine").is_some());
    }

    #[test]
    fn parses_acp_v1_and_v2_session_updates_and_permission_options() {
        let chunk = json!({
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "hello world" }
            }
        });
        assert_eq!(
            parse_acp_session_update(&chunk),
            vec![ParsedAcpUpdate::MessageChunk("hello world".into())]
        );

        let tool = json!({
            "update": {
                "sessionUpdate": "tool_call_update",
                "toolCallId": "c1",
                "title": "Read src/App.tsx",
                "status": "completed"
            }
        });
        assert_eq!(
            parse_acp_session_update(&tool),
            vec![ParsedAcpUpdate::ToolEvent {
                tool_call_id: "c1".into(),
                title: "Read src/App.tsx".into(),
                status: "completed".into(),
            }]
        );

        let perm_params = json!({
            "options": [
                { "optionId": "allow-1", "name": "Allow once", "kind": "allow_once" },
                { "optionId": "reject-1", "name": "Reject", "kind": "reject_once" }
            ]
        });
        assert_eq!(
            select_permission_option_id(&perm_params, true).as_deref(),
            Some("allow-1")
        );
        assert_eq!(
            select_permission_option_id(&perm_params, false).as_deref(),
            Some("reject-1")
        );
    }

    #[test]
    fn extracts_acp_quota_hints_from_error_data_and_cached_usage_updates() {
        let now_secs: u64 = 1_800_000_000;
        let now_ms: u64 = now_secs * 1000;

        // 1. Discussion #3012 style JSON-RPC error with Unix seconds resetsAt
        let err_3012 = json!({
            "code": -32029,
            "message": "Usage limit reached",
            "data": {
                "statusCode": 429,
                "resetsAt": now_secs + 1800,
                "limitType": "five_hour"
            }
        });
        let h1 = extract_acp_quota_hint(&err_3012, None, now_ms).expect("hint 3012");
        assert_eq!(h1.reset_at_ms, Some((now_secs + 1800) * 1000));
        assert!(h1.confirmed_quota_error);
        assert!(!h1.is_weekly_cap);

        // 2. ISO-8601 resetTime string in error.data
        let err_iso = json!({
            "code": -32603,
            "message": "RESOURCE_EXHAUSTED",
            "data": {
                "resetTime": "2027-01-20T00:00:00Z"
            }
        });
        let h_iso = extract_acp_quota_hint(&err_iso, None, now_ms).expect("hint iso");
        assert!(h_iso.reset_at_ms.is_some());
        assert!(h_iso.confirmed_quota_error);

        // 3. Relative retryAfterSeconds and gRPC protobuf retryDelay ("45.5s")
        let err_retry_after = json!({
            "code": -32603,
            "message": "Rate limit exceeded",
            "data": { "retryAfterSeconds": 180 }
        });
        let h_ra = extract_acp_quota_hint(&err_retry_after, None, now_ms).expect("hint retryAfter");
        assert_eq!(h_ra.reset_at_ms, Some(now_ms + 180_000));

        let err_grpc = json!({
            "code": -32603,
            "message": "Quota exceeded",
            "data": { "retryDelay": "45.5s" }
        });
        let h_grpc = extract_acp_quota_hint(&err_grpc, None, now_ms).expect("hint grpc");
        assert_eq!(h_grpc.reset_at_ms, Some(now_ms + 45_500));

        // 4. Discussion #2235 cached usage_update.limits fallback when error lacks timestamp
        let update = json!({
            "update": {
                "sessionUpdate": "usage_update",
                "limits": [
                    {
                        "id": "five_hour",
                        "usedPercent": 100,
                        "windowDurationMins": 300,
                        "resetsAt": now_secs + 600
                    },
                    {
                        "id": "weekly",
                        "usedPercent": 100,
                        "windowDurationMins": 10080,
                        "resetsAt": now_secs + 86_400 * 3
                    }
                ]
            }
        });
        let cached = extract_acp_usage_limits_payload("session/update", &update).expect("cached");
        let generic_err = json!({ "code": -32603, "message": "Rate limit exceeded" });
        let h_cached =
            extract_acp_quota_hint(&generic_err, Some(&cached), now_ms).expect("hint cached");
        assert_eq!(h_cached.reset_at_ms, Some((now_secs + 86_400 * 3) * 1000));
        assert!(h_cached.is_weekly_cap);

        // 5. Non-quota error returns None
        let normal_err = json!({ "code": -32603, "message": "file not found" });
        assert!(extract_acp_quota_hint(&normal_err, Some(&cached), now_ms).is_none());
    }

    #[test]
    fn parses_acp_session_resume_and_load_capabilities() {
        let both = json!({
            "agentCapabilities": {
                "loadSession": true,
                "sessionCapabilities": { "resume": {} }
            }
        });
        assert_eq!(parse_session_resume_capabilities(&both), (true, true));

        let load_only = json!({
            "agentCapabilities": {
                "loadSession": true
            }
        });
        assert_eq!(parse_session_resume_capabilities(&load_only), (true, false));

        let resume_only_snake = json!({
            "agent_capabilities": {
                "load_session": false,
                "session_capabilities": { "resume": true }
            }
        });
        assert_eq!(
            parse_session_resume_capabilities(&resume_only_snake),
            (false, true)
        );

        let disabled = json!({
            "agentCapabilities": {
                "loadSession": false,
                "sessionCapabilities": { "resume": false }
            }
        });
        assert_eq!(parse_session_resume_capabilities(&disabled), (false, false));

        let null_resume = json!({
            "agentCapabilities": {
                "sessionCapabilities": { "resume": null }
            }
        });
        assert_eq!(
            parse_session_resume_capabilities(&null_resume),
            (false, false)
        );
    }

    #[test]
    fn parses_image_prompt_capability_and_builds_blocks() {
        let cap_yes = json!({
            "agentCapabilities": {
                "promptCapabilities": { "image": true }
            }
        });
        assert!(parse_image_prompt_capability(&cap_yes));

        let cap_no = json!({ "agentCapabilities": {} });
        assert!(!parse_image_prompt_capability(&cap_no));

        // Unsupported falls back to appending path into the text block
        let fb = build_acp_prompt_blocks("看图", &["C:\\tmp\\a.png".into()], false);
        assert_eq!(fb.len(), 1);
        assert!(fb[0]["text"].as_str().unwrap().contains("C:\\tmp\\a.png"));

        // Supported encodes real image file as ACP image content block
        let tmp_img = std::env::temp_dir().join("megacook_acp_img_test.png");
        std::fs::write(&tmp_img, b"\x89PNG\r\n\x1a\n").unwrap();
        let blocks = build_acp_prompt_blocks(
            "看图",
            &[tmp_img.to_string_lossy().to_string()],
            true,
        );
        let _ = std::fs::remove_file(&tmp_img);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0]["type"], "text");
        assert_eq!(blocks[0]["text"], "看图");
        assert_eq!(blocks[1]["type"], "image");
        assert_eq!(blocks[1]["mimeType"], "image/png");
        assert!(!blocks[1]["data"].as_str().unwrap().is_empty());
    }
}
