import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { isTauriRuntime } from "./tauri";
import type {
  AddCommentRequest,
  AdeSnapshot,
  AdeStreamEvent,
  AgentProfile,
  AgentProvider,
  AgentRun,
  CheckRuntimesRequest,
  CodexCloudEnvironment,
  CreateIssueRequest,
  DispatchAgentRequest,
  ImageAttachment,
  Issue,
  IssueStatus,
  ListProviderModelsRequest,
  ProviderModelsResponse,
  RemoteUpdateResult,
  RuntimeUpdateInfo,
  SaveAgentRequest,
  SaveImageAttachmentRequest,
  SshConfigHost,
  SshTestResult,
  TestSshAgentRequest,
  UpdateIssueRequest,
  UpdateRemoteRuntimeRequest,
  WorkspaceDiffInfo,
  WorkspaceFileDiff,
} from "../types";

// ---------- Browser Preview Fallback (persisted in localStorage) ----------

const STORAGE_KEY = "megacook_preview_state_v1";
let mockAdeListeners: Array<(evt: AdeStreamEvent) => void> = [];
const mockTimers = new Map<string, number[]>();
const imagePreviewCache = new Map<string, string>();
const imagePreviewInflight = new Map<string, Promise<string>>();

export function primeImagePreviewCache(path: string, dataUrl: string) {
  if (path && dataUrl) {
    imagePreviewCache.set(path, dataUrl);
  }
}

interface MockStore {
  nextIssueSeq: number;
  nextRunSeq: number;
  snapshot: AdeSnapshot;
}

function defaultMockStore(): MockStore {
  const now = Date.now();
  return {
    nextIssueSeq: 5,
    nextRunSeq: 2,
    snapshot: {
      runtimes: [
        {
          provider: "cursor",
          displayName: "Cursor Agent",
          commandName: "cursor-agent",
          available: true,
          resolvedPath: "C:\\Users\\developer\\AppData\\Local\\cursor-agent\\cursor-agent.ps1",
          versionHint: "本地已就绪 (预览)",
        },
        {
          provider: "codex",
          displayName: "Codex",
          commandName: "codex",
          available: true,
          resolvedPath: "C:\\Users\\developer\\AppData\\Roaming\\npm\\codex.cmd",
          versionHint: "官方 CLI (预览)",
        },
        {
          provider: "antigravity",
          displayName: "Antigravity",
          commandName: "agy",
          available: true,
          resolvedPath: "C:\\Users\\developer\\AppData\\Local\\agy\\bin\\agy.exe",
          versionHint: "本地已就绪 (预览)",
        },
        {
          provider: "gemini",
          displayName: "Gemini CLI",
          commandName: "gemini",
          available: true,
          resolvedPath: "C:\\Users\\developer\\AppData\\Roaming\\npm\\gemini.cmd",
          versionHint: "本地已就绪 (预览)",
        },
        {
          provider: "codebuddy",
          displayName: "CodeBuddy",
          commandName: "codebuddy",
          available: true,
          resolvedPath: "C:\\Users\\developer\\AppData\\Roaming\\npm\\codebuddy.cmd",
          versionHint: "2.190.0",
        },
        {
          provider: "claude",
          displayName: "Claude Code",
          commandName: "claude",
          available: false,
          resolvedPath: null,
          versionHint: null,
        },
        {
          provider: "opencode",
          displayName: "OpenCode",
          commandName: "opencode",
          available: false,
          resolvedPath: null,
          versionHint: null,
        },
      ],
      agents: [
        {
          id: "agent-ts-builder",
          name: "Coder",
          role: "主力开发 Agent",
          provider: "cursor",
          avatarColor: "sky",
          instructions: "",
          model: "",
          customCommand: "",
          extraArgs: "",
          autoMoveToReview: true,
          createdAtMs: now - 3600_000,
        },
        {
          id: "agent-architect",
          name: "Architect",
          role: "重构与缺陷排查 Agent",
          provider: "codex",
          avatarColor: "violet",
          instructions: "",
          model: "",
          customCommand: "",
          extraArgs: "",
          autoMoveToReview: true,
          createdAtMs: now - 3600_000,
        },
        {
          id: "agent-reviewer",
          name: "Code Reviewer",
          role: "代码评审与质量审计 Agent",
          provider: "gemini",
          avatarColor: "emerald",
          instructions: "",
          model: "",
          customCommand: "",
          extraArgs: "",
          autoMoveToReview: false,
          createdAtMs: now - 3600_000,
        },
      ],
      issues: [
        {
          id: "issue-1",
          identifier: "TASK-1",
          title: "梳理项目构建与类型检查自动化链路",
          description:
            "检查当前工作区构建脚本与类型检查流程，确认无类型警告并输出可优化建议。",
          status: "todo",
          priority: "high",
          assigneeType: "agent",
          assigneeId: "agent-ts-builder",
          labels: ["TypeScript", "Feature"],
          position: 1000,
          comments: [],
          activities: [
            {
              id: "act-1",
              kind: "created",
              actorName: "Developer",
              summary: "创建了 TASK-1（拖拽至 In Progress 或点击派发即可启动 Agent）",
              fromStatus: null,
              toStatus: "todo",
              handoffAgentId: "agent-ts-builder",
              createdAtMs: now - 1800_000,
            },
          ],
          createdAtMs: now - 1800_000,
          updatedAtMs: now - 1800_000,
        },
        {
          id: "issue-2",
          identifier: "TASK-2",
          title: "排查断线重连后的客户端状态同步偏差",
          description:
            "定位网络抖动后的客户端预测偏差，确认服务端下发时间戳与本地缓存一致性。",
          status: "in_progress",
          priority: "urgent",
          assigneeType: "agent",
          assigneeId: "agent-architect",
          labels: ["Bug", "Backend"],
          position: 1000,
          comments: [
            {
              id: "cmt-seed-1",
              authorType: "human",
              authorId: "developer",
              authorName: "Developer",
              body: "优先排查 `src/sync/StateSync.ts` 中的重连恢复逻辑。",
              runId: null,
              createdAtMs: now - 900_000,
            },
          ],
          activities: [
            {
              id: "act-2",
              kind: "created",
              actorName: "Developer",
              summary: "创建了 TASK-2",
              fromStatus: null,
              toStatus: "in_progress",
              handoffAgentId: "agent-architect",
              createdAtMs: now - 1200_000,
            },
          ],
          createdAtMs: now - 1200_000,
          updatedAtMs: now - 600_000,
        },
        {
          id: "issue-3",
          identifier: "TASK-3",
          title: "审计核心配置表与脚本引用一致性",
          description:
            "结合静态检查与配置校验结果，排查近期配置潜在异常并汇总修复建议。",
          status: "backlog",
          priority: "medium",
          assigneeType: "agent",
          assigneeId: "agent-reviewer",
          labels: ["Config", "Review"],
          position: 1000,
          comments: [],
          activities: [
            {
              id: "act-3",
              kind: "created",
              actorName: "Developer",
              summary: "创建了 TASK-3（Backlog 为停泊区，移出后才触发 Agent）",
              fromStatus: null,
              toStatus: "backlog",
              handoffAgentId: null,
              createdAtMs: now - 2400_000,
            },
          ],
          createdAtMs: now - 2400_000,
          updatedAtMs: now - 2400_000,
        },
        {
          id: "issue-4",
          identifier: "TASK-4",
          title: "评审本轮前端界面重构 Diff",
          description:
            "检查组件状态流转、空值保护与多分辨率布局适配，输出评审结论。",
          status: "in_review",
          priority: "low",
          assigneeType: "agent",
          assigneeId: "agent-reviewer",
          labels: ["UI", "Review"],
          position: 1000,
          comments: [
            {
              id: "cmt-seed-2",
              authorType: "agent",
              authorId: "agent-ts-builder",
              authorName: "Coder",
              body: "已完成页面组件拆分，TS 编译通过，已移交 In Review 等待评审。",
              runId: null,
              createdAtMs: now - 400_000,
            },
          ],
          activities: [
            {
              id: "act-4",
              kind: "handoff",
              actorName: "Coder",
              summary: "状态从 In Progress → In Review，自动交接给 Code Reviewer",
              fromStatus: "in_progress",
              toStatus: "in_review",
              handoffAgentId: "agent-reviewer",
              createdAtMs: now - 400_000,
            },
          ],
          createdAtMs: now - 3000_000,
          updatedAtMs: now - 400_000,
        },
      ],
      runs: [],
      handoffs: {
        in_review: "agent-reviewer",
      },
      autoUpdateRuntimes: true,
      autoResumeOnQuota: true,
      runtimeUpdates: [],
      sessions: [],
    },
  };
}

function loadMockStore(): MockStore {
  try {
    const raw = localStorage.getItem(STORAGE_KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as MockStore;
      if (parsed?.snapshot?.issues && parsed?.snapshot?.agents) {
        if (typeof parsed.snapshot.autoUpdateRuntimes !== "boolean") {
          parsed.snapshot.autoUpdateRuntimes = true;
        }
        if (typeof parsed.snapshot.autoResumeOnQuota !== "boolean") {
          parsed.snapshot.autoResumeOnQuota = true;
        }
        if (!Array.isArray(parsed.snapshot.runtimeUpdates)) {
          parsed.snapshot.runtimeUpdates = [];
        }
        if (!Array.isArray(parsed.snapshot.sessions)) {
          parsed.snapshot.sessions = [];
        }
        return parsed;
      }
    }
  } catch {
    // ignore corrupted local storage
  }
  const init = defaultMockStore();
  saveMockStore(init);
  return init;
}

function saveMockStore(store: MockStore) {
  try {
    localStorage.setItem(STORAGE_KEY, JSON.stringify(store));
  } catch {
    // ignore storage quota errors
  }
}

function emitMockAde(evt: AdeStreamEvent) {
  mockAdeListeners.forEach((cb) => cb(evt));
}

function statusLabel(s: IssueStatus): string {
  switch (s) {
    case "backlog":
      return "Backlog";
    case "todo":
      return "Todo";
    case "in_progress":
      return "In Progress";
    case "in_review":
      return "In Review";
    case "blocked":
      return "Blocked";
    case "done":
      return "Done";
    case "cancelled":
      return "Cancelled";
  }
}

function isDispatchable(s: IssueStatus): boolean {
  return s === "todo" || s === "in_progress" || s === "in_review";
}

function mockDispatch(req: DispatchAgentRequest): AgentRun {
  const store = loadMockStore();
  const issue = store.snapshot.issues.find((i) => i.id === req.issueId);
  if (!issue) throw new Error("未找到 Issue");

  const active = store.snapshot.runs.find(
    (r) =>
      r.issueId === issue.id &&
      (r.status === "running" || r.status === "waiting_quota"),
  );
  if (active) throw new Error("该 Issue 当前已有正在运行的 Agent 任务");

  const agentId =
    req.agentId ??
    (issue.assigneeType === "agent" ? issue.assigneeId : null);
  if (!agentId) throw new Error("请先为该 Issue 指派一个 Agent");

  const agent = store.snapshot.agents.find((a) => a.id === agentId);
  if (!agent) throw new Error("未找到对应 Agent");

  const now = Date.now();
  const runId = `mock-arun-${store.nextRunSeq++}`;
  const trigger = req.trigger ?? "manual";

  if (issue.status === "backlog" || issue.status === "todo") {
    const prev = issue.status;
    issue.status = "in_progress";
    issue.activities.push({
      id: `act-${now}-move`,
      kind: "status_changed",
      actorName: agent.name,
      summary: `开始执行，状态从 ${statusLabel(prev)} → In Progress`,
      fromStatus: prev,
      toStatus: "in_progress",
      handoffAgentId: agent.id,
      createdAtMs: now,
    });
  }
  issue.activities.push({
    id: `act-${now}-start`,
    kind: "run_started",
    actorName: agent.name,
    summary: `启动 Agent 运行 (${trigger})`,
    fromStatus: null,
    toStatus: null,
    handoffAgentId: agent.id,
    createdAtMs: now,
  });
  issue.updatedAtMs = now;

  const run: AgentRun = {
    runId,
    issueId: issue.id,
    issueIdentifier: issue.identifier,
    agentId: agent.id,
    agentName: agent.name,
    provider: agent.provider,
    trigger,
    status: "running",
    startedAtMs: now,
    endedAtMs: null,
    exitCode: null,
    changedFiles: [],
    summary: null,
    logs: [],
  };

  store.snapshot.runs.unshift(run);
  saveMockStore(store);
  emitMockAde({ type: "runStarted", run: structuredClone(run) });
  emitMockAde({
    type: "snapshotUpdated",
    snapshot: structuredClone(store.snapshot),
  });

  const lines: Array<{ delay: number; stream: "system" | "stdout"; text: string }> = [
    {
      delay: 180,
      stream: "system",
      text: `▶ [预览模式] Agent [${agent.name}] 开始处理 ${issue.identifier} — ${issue.title}`,
    },
    {
      delay: 650,
      stream: "stdout",
      text: `正在读取工作区上下文并分析相关文件...`,
    },
    {
      delay: 1350,
      stream: "stdout",
      text: `已完成静态分析与最小化方案推演（桌面 Tauri 模式下将调用真实本地 ${agent.provider} CLI 执行）。`,
    },
    {
      delay: 2100,
      stream: "system",
      text: `✓ Agent 运行完成 (exit 0)`,
    },
  ];

  const ids: number[] = [];
  lines.forEach((item, idx) => {
    const tid = window.setTimeout(() => {
      const s = loadMockStore();
      const target = s.snapshot.runs.find((r) => r.runId === runId);
      if (!target || target.status !== "running") return;
      const line = {
        seq: idx + 1,
        timestampMs: Date.now(),
        stream: item.stream,
        text: item.text,
      };
      target.logs.push(line);
      saveMockStore(s);
      emitMockAde({ type: "runLogAppended", runId, line });
    }, item.delay);
    ids.push(tid);
  });

  const finishId = window.setTimeout(() => {
    const s = loadMockStore();
    const target = s.snapshot.runs.find((r) => r.runId === runId);
    if (!target || target.status !== "running") return;
    const endedAtMs = Date.now();
    const changedFiles = ["src/sync/StateSync.ts"];
    const summary = `[预览模式] 已完成 ${issue.identifier} 分析与建议。请在 Tauri 桌面端运行以驱动本地 ${agent.provider} CLI 执行真实代码修改。`;
    target.status = "succeeded";
    target.exitCode = 0;
    target.endedAtMs = endedAtMs;
    target.changedFiles = changedFiles;
    target.summary = summary;

    const targetIssue = s.snapshot.issues.find((i) => i.id === issue.id);
    if (targetIssue) {
      targetIssue.comments.push({
        id: `cmt-${endedAtMs}`,
        authorType: "agent",
        authorId: agent.id,
        authorName: agent.name,
        body: summary,
        runId,
        createdAtMs: endedAtMs,
      });
      if (agent.autoMoveToReview && targetIssue.status === "in_progress") {
        targetIssue.status = "in_review";
        targetIssue.activities.push({
          id: `act-${endedAtMs}-review`,
          kind: "status_changed",
          actorName: agent.name,
          summary: "执行成功，自动移至 In Review 等待评审",
          fromStatus: "in_progress",
          toStatus: "in_review",
          handoffAgentId: agent.id,
          createdAtMs: endedAtMs,
        });
      }
      targetIssue.updatedAtMs = endedAtMs;
    }

    saveMockStore(s);
    mockTimers.delete(runId);
    emitMockAde({
      type: "runFinished",
      runId,
      status: "succeeded",
      exitCode: 0,
      endedAtMs,
      changedFiles,
      summary,
    });
    emitMockAde({
      type: "snapshotUpdated",
      snapshot: structuredClone(s.snapshot),
    });
  }, 2400);
  ids.push(finishId);
  mockTimers.set(runId, ids);

  return run;
}

function mockProviderModels(provider: AgentProvider): ProviderModelsResponse {
  switch (provider) {
    case "cursor":
      return {
        provider,
        currentModelId: "auto-smart",
        source: "acp",
        acpSupported: true,
        note: "预览模式：桌面端将实时通过 cursor-agent acp 读取模型列表",
        models: [
          { id: "auto-smart", name: "Auto Smart", description: "自动路由模型", isDefault: true },
          { id: "composer-2.5", name: "Composer 2.5", description: "Cursor 自研编码模型", isDefault: false },
          { id: "gpt-6.2-sol", name: "GPT-6.2 Sol", description: "高推理能力", isDefault: false },
          { id: "gemini-4-neon", name: "Gemini 4 Neon", description: "大上下文与代码理解", isDefault: false },
        ],
      };
    case "codex":
      return {
        provider,
        currentModelId: "gpt-6.3-astra",
        source: "codex_app_server",
        acpSupported: true,
        note: "预览模式：桌面端将通过官方 codex app-server (model/list) 实时读取",
        models: [
          {
            id: "gpt-6.3-astra",
            name: "GPT-6.3 Astra",
            description: "默认推理强度: medium",
            isDefault: true,
            supportedReasoningEfforts: ["low", "medium", "high", "xhigh", "max", "ultra", "persistent"],
            defaultReasoningEffort: "medium",
          },
          {
            id: "gpt-6.2-sol",
            name: "GPT-6.2 Sol",
            description: "默认推理强度: low",
            isDefault: false,
            supportedReasoningEfforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
            defaultReasoningEffort: "low",
          },
          {
            id: "gpt-6.2-astra",
            name: "GPT-6.2 Astra",
            description: "默认推理强度: low",
            isDefault: false,
            supportedReasoningEfforts: ["low", "medium", "high", "xhigh", "max", "ultra"],
            defaultReasoningEffort: "low",
          },
        ],
      };
    case "antigravity":
      return {
        provider,
        currentModelId: "gemini-4-neon-high",
        source: "acp",
        acpSupported: true,
        note: "预览模式：桌面端将实时通过 agy acp / agy models 读取模型列表",
        models: [
          { id: "gemini-4-neon-high", name: "Gemini 4 Neon (High)", description: "旗舰推理与复杂架构", isDefault: true },
          { id: "gemini-4-neon-medium", name: "Gemini 4 Neon (Medium)", description: "均衡旗舰推理", isDefault: false },
          { id: "gemini-4-neon-xhigh", name: "Gemini 4 Neon (Extra High)", description: "深度推理与高难排查", isDefault: false },
          { id: "gemini-4-carbon-high", name: "Gemini 4 Carbon (High)", description: "前沿高速推理模型", isDefault: false },
          { id: "gemini-4-hydrogen", name: "Gemini 4 Hydrogen", description: "低延迟快速迭代（全计划可用）", isDefault: false },
          { id: "orchestrator-default", name: "Orchestrator", description: "规划与执行协同模型", isDefault: false },
        ],
      };
    case "gemini":
      return {
        provider,
        currentModelId: "gemini-2.5-pro",
        source: "preset",
        acpSupported: true,
        note: "Gemini CLI 支持 ACP 握手，但未在 session/new 返回 models 字段，已使用预设列表",
        models: [
          { id: "gemini-2.5-pro", name: "Gemini 2.5 Pro", description: "复杂推理与代码重构", isDefault: true },
          { id: "gemini-2.5-flash", name: "Gemini 2.5 Flash", description: "低延迟快速迭代", isDefault: false },
          { id: "gemini-3-pro-preview", name: "Gemini 3 Pro Preview", description: "新一代预览模型", isDefault: false },
        ],
      };
    case "codebuddy":
      return {
        provider,
        currentModelId: "default-model",
        source: "cli",
        acpSupported: true,
        note: "CodeBuddy 模型与别名列表",
        models: [
          { id: "default-model", name: "default-model", description: "默认模型别名", isDefault: true },
          { id: "primary-model", name: "primary-model", description: "主力开发别名", isDefault: false },
          { id: "balanced-model", name: "balanced-model", description: "均衡推荐别名", isDefault: false },
          { id: "deep-model", name: "deep-model", description: "深度推理别名", isDefault: false },
          { id: "gpt-5.6-sol", name: "gpt-5.6-sol", description: "GPT 5.6 Sol", isDefault: false },
          { id: "glm-5.3", name: "glm-5.3", description: "GLM 5.3", isDefault: false },
          { id: "kimi-k3", name: "kimi-k3", description: "Kimi K3", isDefault: false },
        ],
      };
    case "claude":
      return {
        provider,
        currentModelId: "sonnet",
        source: "preset",
        acpSupported: false,
        note: "Claude CLI 预设模型列表",
        models: [
          { id: "sonnet", name: "Claude Sonnet (Alias)", description: "日常研发推荐", isDefault: true },
          { id: "opus", name: "Claude Opus (Alias)", description: "深度架构与复杂重构", isDefault: false },
          { id: "haiku", name: "Claude Haiku (Alias)", description: "轻量快速任务", isDefault: false },
          { id: "claude-sonnet-4-6", name: "Claude Sonnet 4.6", description: "固定版本", isDefault: false },
          { id: "claude-opus-4-6", name: "Claude Opus 4.6", description: "固定版本", isDefault: false },
        ],
      };
    default:
      return {
        provider,
        currentModelId: null,
        source: "none",
        acpSupported: false,
        note: "桌面端会优先尝试 ACP 探测，否则支持手动输入模型 ID",
        models: [],
      };
  }
}

// ---------- Unified Public ADE API ----------

export const adeApi = {
  async getSnapshot(): Promise<AdeSnapshot> {
    if (!isTauriRuntime()) {
      return structuredClone(loadMockStore().snapshot);
    }
    return invoke<AdeSnapshot>("ade_get_snapshot");
  },

  async createIssue(request: CreateIssueRequest): Promise<Issue> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const now = Date.now();
      const seq = store.nextIssueSeq++;
      const status: IssueStatus = request.status ?? "todo";
      const maxPos = store.snapshot.issues
        .filter((i) => i.status === status)
        .reduce((m, i) => Math.max(m, i.position), 0);

      let assigneeType = request.assigneeType ?? null;
      let assigneeId = request.assigneeId ?? null;
      if (!assigneeId && store.snapshot.handoffs[status]) {
        assigneeType = "agent";
        assigneeId = store.snapshot.handoffs[status] ?? null;
      }

      const issue: Issue = {
        id: `issue-${seq}-${now}`,
        identifier: `TASK-${seq}`,
        workspaceId: request.workspaceId ?? "ws-default",
        title: request.title.trim(),
        description: request.description ?? "",
        status,
        priority: request.priority ?? "medium",
        assigneeType,
        assigneeId,
        labels: request.labels ?? [],
        position: maxPos + 1000,
        supervisorAgentId: request.supervisorAgentId ?? null,
        attachments: request.attachments ?? [],
        comments: [],
        activities: [
          {
            id: `act-${now}`,
            kind: "created",
            actorName: "Developer",
            summary: `创建了 TASK-${seq}`,
            fromStatus: null,
            toStatus: status,
            handoffAgentId: assigneeType === "agent" ? assigneeId : null,
            createdAtMs: now,
          },
        ],
        createdAtMs: now,
        updatedAtMs: now,
      };
      store.snapshot.issues.push(issue);
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });

      if (
        request.autoDispatch &&
        isDispatchable(status) &&
        assigneeType === "agent" &&
        assigneeId
      ) {
        mockDispatch({ issueId: issue.id, agentId: assigneeId, trigger: "assign" });
      }
      return structuredClone(issue);
    }
    return invoke<Issue>("ade_create_issue", { request });
  },

  async updateIssue(request: UpdateIssueRequest): Promise<Issue> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const issue = store.snapshot.issues.find((i) => i.id === request.id);
      if (!issue) throw new Error("未找到 Issue");
      const now = Date.now();
      const oldStatus = issue.status;
      const oldAssignee = issue.assigneeId;

      if (request.workspaceId !== undefined && request.workspaceId) {
        issue.workspaceId = request.workspaceId;
      }
      if (request.title !== undefined && request.title.trim()) {
        issue.title = request.title.trim();
      }
      if (request.description !== undefined) issue.description = request.description;
      if (request.priority !== undefined) issue.priority = request.priority;
      if (request.labels !== undefined) issue.labels = request.labels;
      if (request.position !== undefined) issue.position = request.position;
      if (request.attachments !== undefined) issue.attachments = request.attachments;
      if (request.updateSupervisor) {
        const nextSup = request.supervisorAgentId?.trim() || null;
        if (nextSup !== (issue.supervisorAgentId ?? null)) {
          issue.supervisorAgentId = nextSup;
          const supName = nextSup
            ? store.snapshot.agents.find((a) => a.id === nextSup)?.name
            : null;
          issue.activities.push({
            id: `act-${now}-sup`,
            kind: "assigned",
            actorName: "Developer",
            summary: supName
              ? `监控者设置为 Agent: ${supName}`
              : "监控者切换为 人工（手动）",
            fromStatus: null,
            toStatus: null,
            handoffAgentId: nextSup,
            createdAtMs: now,
          });
        }
      }
      if (request.archived !== undefined && request.archived !== Boolean(issue.archived)) {
        issue.archived = request.archived;
        issue.archivedAtMs = request.archived ? now : null;
        issue.activities.push({
          id: `act-${now}-arch`,
          kind: "status_changed",
          actorName: "Developer",
          summary: request.archived ? "归档了该 Issue" : "从归档恢复了该 Issue",
          fromStatus: null,
          toStatus: null,
          handoffAgentId: null,
          createdAtMs: now,
        });
      }

      let handoffAgent: string | null = null;
      let statusChanged = false;
      if (request.status && request.status !== oldStatus) {
        statusChanged = true;
        issue.status = request.status;
        const h = store.snapshot.handoffs[request.status];
        if (h && store.snapshot.agents.some((a) => a.id === h)) {
          issue.assigneeType = "agent";
          issue.assigneeId = h;
          handoffAgent = h;
        }
        const handoffName = handoffAgent
          ? store.snapshot.agents.find((a) => a.id === handoffAgent)?.name
          : null;
        issue.activities.push({
          id: `act-${now}-st`,
          kind: handoffAgent ? "handoff" : "status_changed",
          actorName: "Developer",
          summary: handoffName
            ? `状态从 ${statusLabel(oldStatus)} → ${statusLabel(request.status)}，自动交接给 ${handoffName}`
            : `状态从 ${statusLabel(oldStatus)} 变更为 ${statusLabel(request.status)}`,
          fromStatus: oldStatus,
          toStatus: request.status,
          handoffAgentId: handoffAgent,
          createdAtMs: now,
        });
      }

      let assigneeChanged = false;
      if (request.updateAssignee) {
        assigneeChanged = request.assigneeId !== oldAssignee;
        issue.assigneeType = request.assigneeType ?? null;
        issue.assigneeId = request.assigneeId ?? null;
      }

      issue.updatedAtMs = now;
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });

      if (request.autoDispatch && isDispatchable(issue.status)) {
        if (handoffAgent) {
          mockDispatch({ issueId: issue.id, agentId: handoffAgent, trigger: "handoff" });
        } else if (issue.assigneeType === "agent" && issue.assigneeId) {
          if (
            statusChanged &&
            (oldStatus === "backlog" || issue.status === "in_progress")
          ) {
            mockDispatch({ issueId: issue.id, agentId: issue.assigneeId, trigger: "move" });
          } else if (assigneeChanged) {
            mockDispatch({ issueId: issue.id, agentId: issue.assigneeId, trigger: "assign" });
          }
        }
      }

      return structuredClone(issue);
    }
    return invoke<Issue>("ade_update_issue", { request });
  },

  async archiveStatusIssues(status: IssueStatus): Promise<number> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const now = Date.now();
      let count = 0;
      for (const issue of store.snapshot.issues) {
        if (issue.status === status && !issue.archived) {
          issue.archived = true;
          issue.archivedAtMs = now;
          issue.updatedAtMs = now;
          count++;
        }
      }
      if (count > 0) {
        saveMockStore(store);
        emitMockAde({
          type: "snapshotUpdated",
          snapshot: structuredClone(store.snapshot),
        });
      }
      return count;
    }
    return invoke<number>("ade_archive_status_issues", { status });
  },

  async deleteIssue(issueId: string): Promise<void> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      store.snapshot.issues = store.snapshot.issues.filter((i) => i.id !== issueId);
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });
      return;
    }
    return invoke<void>("ade_delete_issue", { issueId });
  },

  async addComment(request: AddCommentRequest): Promise<Issue> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const issue = store.snapshot.issues.find((i) => i.id === request.issueId);
      if (!issue) throw new Error("未找到 Issue");
      const now = Date.now();
      const attachments = request.attachments ?? [];
      issue.comments.push({
        id: `cmt-${now}`,
        authorType: "human",
        authorId: "developer",
        authorName: request.authorName ?? "Developer",
        body: request.body.trim(),
        attachments,
        runId: null,
        createdAtMs: now,
      });
      issue.updatedAtMs = now;
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });

      const trimmed = request.body.trim();
      const lower = trimmed.toLowerCase();
      const skipTrigger =
        request.triggerAgent === false ||
        lower === "/note" ||
        lower.startsWith("/note ") ||
        lower.startsWith("/note\n");
      if (!skipTrigger && (trimmed || attachments.length > 0)) {
        const mentioned = store.snapshot.agents.find(
          (a) =>
            lower.includes(`@${a.name.toLowerCase()}`) ||
            lower.includes(`@${a.name.toLowerCase().replace(/\s+/g, "")}`),
        );
        const targetId =
          mentioned?.id ??
          request.targetAgentId ??
          (issue.assigneeType === "agent" ? issue.assigneeId : null);
        if (targetId) {
          mockDispatch({
            issueId: issue.id,
            agentId: targetId,
            promptNote: trimmed || "请查看附带的图片并继续处理。",
            trigger: mentioned ? "mention" : "comment",
            freshSession: request.freshSession,
          });
        }
      }
      return structuredClone(issue);
    }
    return invoke<Issue>("ade_add_comment", { request });
  },

  async saveAgent(request: SaveAgentRequest): Promise<AgentProfile> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const now = Date.now();
      let saved: AgentProfile;
      if (request.id) {
        const idx = store.snapshot.agents.findIndex((a) => a.id === request.id);
        if (idx < 0) throw new Error("未找到 Agent");
        saved = {
          ...store.snapshot.agents[idx],
          name: request.name.trim(),
          role: request.role.trim(),
          provider: request.provider,
          avatarColor: request.avatarColor,
          instructions: request.instructions,
          model: request.model ?? "",
          customCommand: request.customCommand ?? "",
          extraArgs: request.extraArgs ?? "",
          autoMoveToReview: request.autoMoveToReview ?? true,
          ssh: request.ssh ?? null,
          codexCloud:
            request.provider === "codex" && !request.ssh?.enabled
              ? (request.codexCloud ?? null)
              : null,
        };
        store.snapshot.agents[idx] = saved;
      } else {
        saved = {
          id: `agent-${now}`,
          name: request.name.trim(),
          role: request.role.trim(),
          provider: request.provider,
          avatarColor: request.avatarColor,
          instructions: request.instructions,
          model: request.model ?? "",
          customCommand: request.customCommand ?? "",
          extraArgs: request.extraArgs ?? "",
          autoMoveToReview: request.autoMoveToReview ?? true,
          ssh: request.ssh ?? null,
          codexCloud:
            request.provider === "codex" && !request.ssh?.enabled
              ? (request.codexCloud ?? null)
              : null,
          createdAtMs: now,
        };
        store.snapshot.agents.push(saved);
      }
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });
      return structuredClone(saved);
    }
    return invoke<AgentProfile>("ade_save_agent", { request });
  },

  async deleteAgent(agentId: string): Promise<void> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      store.snapshot.agents = store.snapshot.agents.filter((a) => a.id !== agentId);
      for (const key of Object.keys(store.snapshot.handoffs) as IssueStatus[]) {
        if (store.snapshot.handoffs[key] === agentId) {
          delete store.snapshot.handoffs[key];
        }
      }
      for (const issue of store.snapshot.issues) {
        if (issue.supervisorAgentId === agentId) {
          issue.supervisorAgentId = null;
        }
      }
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });
      return;
    }
    return invoke<void>("ade_delete_agent", { agentId });
  },

  async setHandoffs(
    handoffs: Partial<Record<IssueStatus, string>>,
  ): Promise<Partial<Record<IssueStatus, string>>> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      store.snapshot.handoffs = { ...handoffs };
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });
      return structuredClone(store.snapshot.handoffs);
    }
    return invoke<Partial<Record<IssueStatus, string>>>("ade_set_handoffs", {
      handoffs,
    });
  },

  async dispatchAgent(request: DispatchAgentRequest): Promise<AgentRun> {
    if (!isTauriRuntime()) {
      return mockDispatch(request);
    }
    return invoke<AgentRun>("ade_dispatch_agent", { request });
  },

  async cancelAgentRun(runId: string): Promise<void> {
    if (!isTauriRuntime()) {
      const timers = mockTimers.get(runId);
      if (timers) {
        timers.forEach((id) => window.clearTimeout(id));
        mockTimers.delete(runId);
      }
      const store = loadMockStore();
      const run = store.snapshot.runs.find((r) => r.runId === runId);
      if (
        run &&
        (run.status === "running" || run.status === "waiting_quota")
      ) {
        run.status = "cancelled";
        run.quotaWait = null;
        run.endedAtMs = Date.now();
        saveMockStore(store);
        emitMockAde({
          type: "runFinished",
          runId,
          status: "cancelled",
          exitCode: null,
          endedAtMs: run.endedAtMs,
          changedFiles: [],
          summary: "已手动停止",
        });
        emitMockAde({
          type: "snapshotUpdated",
          snapshot: structuredClone(store.snapshot),
        });
      }
      return;
    }
    return invoke<void>("ade_cancel_agent_run", { runId });
  },

  async steerAgentRun(
    runId: string,
    message: string,
    attachments?: ImageAttachment[],
  ): Promise<void> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const run = store.snapshot.runs.find((r) => r.runId === runId);
      if (!run || run.status !== "running") {
        throw new Error("该 Agent 任务未在运行中");
      }
      const imgNote = attachments?.length ? ` [附带 ${attachments.length} 张图片]` : "";
      const line = {
        seq: run.logs.length + 1,
        timestampMs: Date.now(),
        stream: "system" as const,
        text: `⚡ [预览模式 · ACP 中途插话] ${message.trim()}${imgNote}`,
      };
      run.logs.push(line);
      saveMockStore(store);
      emitMockAde({ type: "runLogAppended", runId, line });
      return;
    }
    return invoke<void>("ade_steer_agent_run", {
      runId,
      message,
      attachments: attachments ?? [],
    });
  },

  async saveImageAttachment(
    request: SaveImageAttachmentRequest,
  ): Promise<ImageAttachment> {
    if (!isTauriRuntime()) {
      const now = Date.now();
      const dataUrl = request.dataBase64.startsWith("data:")
        ? request.dataBase64
        : `data:${request.mimeType || "image/png"};base64,${request.dataBase64}`;
      const att: ImageAttachment = {
        id: `img-${now}-${Math.random().toString(36).slice(2, 6)}`,
        fileName: request.fileName || "pasted-image.png",
        mimeType: request.mimeType || "image/png",
        path: dataUrl,
        sizeBytes: Math.floor((request.dataBase64.length * 3) / 4),
        createdAtMs: now,
      };
      primeImagePreviewCache(att.path, dataUrl);
      return att;
    }
    return invoke<ImageAttachment>("ade_save_image_attachment", { request });
  },

  async readImageAttachment(path: string): Promise<string> {
    if (!path) return "";
    if (path.startsWith("data:")) return path;
    const cached = imagePreviewCache.get(path);
    if (cached) return cached;
    if (!isTauriRuntime()) return "";

    const existing = imagePreviewInflight.get(path);
    if (existing) return existing;

    const promise = invoke<string>("ade_read_image_attachment", { path })
      .then((dataUrl) => {
        imagePreviewCache.set(path, dataUrl);
        return dataUrl;
      })
      .finally(() => {
        imagePreviewInflight.delete(path);
      });
    imagePreviewInflight.set(path, promise);
    return promise;
  },

  async getWorkspaceDiff(workspaceId?: string | null): Promise<WorkspaceDiffInfo> {
    if (!isTauriRuntime()) {
      return {
        available: true,
        branch: "main",
        changedFiles: [
          "src/sync/StateSync.ts",
          "src/ui/SummaryPanel.tsx",
        ],
        diffStat:
          " src/sync/StateSync.ts    | 24 +++++++++++---\n src/ui/SummaryPanel.tsx  | 18 +++++++----\n 2 files changed, 29 insertions(+), 13 deletions(-)",
      };
    }
    return invoke<WorkspaceDiffInfo>("ade_get_workspace_diff", {
      workspaceId: workspaceId ?? null,
    });
  },

  async getFileDiff(
    path: string,
    workspaceId?: string | null,
  ): Promise<WorkspaceFileDiff> {
    if (!isTauriRuntime()) {
      return {
        path,
        available: true,
        isUntracked: false,
        isBinary: false,
        truncated: false,
        diff: `--- a/${path}\n+++ b/${path}\n@@ -1,3 +1,4 @@\n // 预览模式模拟 Diff\n-const oldValue = 1;\n+const newValue = 2;\n+export { newValue };`,
      };
    }
    return invoke<WorkspaceFileDiff>("ade_get_file_diff", {
      path,
      workspaceId: workspaceId ?? null,
    });
  },

  async listProviderModels(
    request: ListProviderModelsRequest,
  ): Promise<ProviderModelsResponse> {
    if (!isTauriRuntime()) {
      return mockProviderModels(request.provider);
    }
    return invoke<ProviderModelsResponse>("ade_list_provider_models", {
      request,
    });
  },

  async listSshConfigHosts(): Promise<SshConfigHost[]> {
    if (!isTauriRuntime()) {
      return [];
    }
    return invoke<SshConfigHost[]>("ade_list_ssh_config_hosts");
  },

  async testSshAgent(request: TestSshAgentRequest): Promise<SshTestResult> {
    if (!isTauriRuntime()) {
      return {
        ok: true,
        latencyMs: 42,
        remoteInfo: "Linux preview-host",
        remoteCliPath: `/usr/local/bin/${request.provider}`,
        remoteCwdExists: true,
        remoteHasGit: true,
        message: "预览模式：桌面端将执行真实 SSH 连接与远程 CLI 探测",
      };
    }
    return invoke<SshTestResult>("ade_test_ssh_agent", { request });
  },

  async checkAndUpdateRuntimes(
    request: CheckRuntimesRequest,
  ): Promise<RuntimeUpdateInfo[]> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const now = Date.now();
      const targets = store.snapshot.runtimes.filter(
        (r) =>
          r.available &&
          (!request.providers?.length ||
            request.providers.includes(r.provider)),
      );
      const updates: RuntimeUpdateInfo[] = targets.map((r) => ({
        provider: r.provider,
        currentVersion: r.versionHint ?? "1.0.0",
        latestVersion: r.versionHint ?? "1.0.0",
        state: "up_to_date",
        message: "预览模式：已是最新版本",
        packageName: null,
        checkedAtMs: now,
      }));
      store.snapshot.runtimeUpdates = updates;
      saveMockStore(store);
      emitMockAde({
        type: "runtimeUpdatesChanged",
        runtimeUpdates: updates,
        autoUpdateRuntimes: store.snapshot.autoUpdateRuntimes,
      });
      return updates;
    }
    return invoke<RuntimeUpdateInfo[]>("ade_check_and_update_runtimes", {
      request: {
        autoUpdate: request.autoUpdate ?? false,
        providers: request.providers ?? [],
        forceUpdate: request.forceUpdate ?? false,
      },
    });
  },

  async setAutoUpdateRuntimes(enabled: boolean): Promise<boolean> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      store.snapshot.autoUpdateRuntimes = enabled;
      saveMockStore(store);
      emitMockAde({
        type: "runtimeUpdatesChanged",
        runtimeUpdates: store.snapshot.runtimeUpdates,
        autoUpdateRuntimes: enabled,
      });
      return enabled;
    }
    return invoke<boolean>("ade_set_auto_update_runtimes", { enabled });
  },

  async setAutoResumeOnQuota(enabled: boolean): Promise<boolean> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      store.snapshot.autoResumeOnQuota = enabled;
      saveMockStore(store);
      emitMockAde({
        type: "snapshotUpdated",
        snapshot: structuredClone(store.snapshot),
      });
      return enabled;
    }
    return invoke<boolean>("ade_set_auto_resume_on_quota", { enabled });
  },

  async resumeWaitingRunNow(runId: string): Promise<void> {
    if (!isTauriRuntime()) {
      const store = loadMockStore();
      const run = store.snapshot.runs.find((r) => r.runId === runId);
      if (run && run.status === "waiting_quota") {
        run.status = "running";
        run.quotaWait = null;
        saveMockStore(store);
        emitMockAde({ type: "runResumed", runId });
        emitMockAde({
          type: "snapshotUpdated",
          snapshot: structuredClone(store.snapshot),
        });
      }
      return;
    }
    return invoke<void>("ade_resume_waiting_run_now", { runId });
  },

  async updateRemoteRuntime(
    request: UpdateRemoteRuntimeRequest,
  ): Promise<RemoteUpdateResult> {
    if (!isTauriRuntime()) {
      return {
        ok: true,
        beforeVersion: "1.0.0",
        afterVersion: "1.0.1",
        message: "预览模式：桌面端将通过 SSH 更新远程 Agent CLI",
      };
    }
    return invoke<RemoteUpdateResult>("ade_update_remote_runtime", { request });
  },

  async listCodexCloudEnvironments(): Promise<CodexCloudEnvironment[]> {
    if (!isTauriRuntime()) {
      return [];
    }
    try {
      return await invoke<CodexCloudEnvironment[]>(
        "ade_list_codex_cloud_environments",
      );
    } catch {
      return [];
    }
  },

  async subscribeAdeEvents(
    handler: (event: AdeStreamEvent) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) {
      mockAdeListeners.push(handler);
      return () => {
        mockAdeListeners = mockAdeListeners.filter((fn) => fn !== handler);
      };
    }
    return listen<AdeStreamEvent>("ade-event", (evt) => {
      handler(evt.payload);
    });
  },
};
