import { useMemo, useState } from "react";
import {
  ArrowUpCircle,
  Bot,
  CheckCircle2,
  Cpu,
  Download,
  Edit3,
  FolderGit2,
  GitMerge,
  Loader2,
  Plus,
  RefreshCw,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import { adeApi } from "../../api/ade";
import type {
  AdeSnapshot,
  AgentProfile,
  AgentProvider,
  IssueStatus,
  ProviderModelsResponse,
  RuntimeUpdateInfo,
  SaveAgentRequest,
  WorkspaceEntry,
} from "../../types";
import {
  AVATAR_COLOR_MAP,
  BUILT_IN_STATUS_ORDER,
  PROVIDER_META,
  STATUS_META,
  formatDurationMs,
  formatRelativeTime,
} from "./config";
import { AgentAvatar, StatusIcon } from "./Glyphs";
import { ModelPicker } from "./ModelPicker";
import { clearProviderOptions, effortSettings, speedSettings } from "./agentOptions";
import { getWorkspaceColorMeta } from "../workspaceMeta";

interface AgentsViewProps {
  ade: AdeSnapshot;
  workspaces?: WorkspaceEntry[];
  refreshing: boolean;
  onRefresh: () => void;
  onSaveAgent: (req: SaveAgentRequest) => Promise<void>;
  onDeleteAgent: (agentId: string) => Promise<void>;
  onSetHandoffs: (
    handoffs: Partial<Record<IssueStatus, string>>,
  ) => Promise<void>;
  onOpenIssue: (issueId: string) => void;
  onOpenProjects?: () => void;
}

const PROVIDERS: AgentProvider[] = [
  "cursor",
  "codex",
  "antigravity",
  "gemini",
  "codebuddy",
  "claude",
  "opencode",
  "custom",
];

const AVATAR_COLORS = Object.keys(AVATAR_COLOR_MAP);

export function AgentsView({
  ade,
  workspaces = [],
  refreshing,
  onRefresh,
  onSaveAgent,
  onDeleteAgent,
  onSetHandoffs,
  onOpenIssue,
  onOpenProjects,
}: AgentsViewProps) {
  const [editing, setEditing] = useState<SaveAgentRequest | null>(null);
  const speed = editing?.provider === "codex" ? speedSettings(editing.extraArgs) : null;
  const [saving, setSaving] = useState(false);
  const [activeModelCatalog, setActiveModelCatalog] =
    useState<ProviderModelsResponse | null>(null);
  const [togglingAutoUpdate, setTogglingAutoUpdate] = useState(false);
  const [togglingAutoResume, setTogglingAutoResume] = useState(false);

  const workspaceMap = useMemo(
    () => new Map(workspaces.map((w) => [w.id, w])),
    [workspaces],
  );

  const runtimeUpdateMap = useMemo(
    () => new Map(ade.runtimeUpdates.map((u) => [u.provider, u])),
    [ade.runtimeUpdates],
  );

  const anyRuntimeBusy = useMemo(
    () =>
      ade.runtimeUpdates.some(
        (u) => u.state === "checking" || u.state === "updating",
      ),
    [ade.runtimeUpdates],
  );

  const handleCheckAllRuntimes = async (autoUpdate: boolean) => {
    await adeApi.checkAndUpdateRuntimes({
      autoUpdate,
      forceUpdate: autoUpdate,
    });
  };

  const handleUpdateSingleRuntime = async (provider: AgentProvider) => {
    await adeApi.checkAndUpdateRuntimes({
      autoUpdate: true,
      forceUpdate: true,
      providers: [provider],
    });
  };

  const handleToggleAutoUpdate = async (enabled: boolean) => {
    setTogglingAutoUpdate(true);
    try {
      await adeApi.setAutoUpdateRuntimes(enabled);
    } finally {
      setTogglingAutoUpdate(false);
    }
  };

  const handleToggleAutoResume = async (enabled: boolean) => {
    setTogglingAutoResume(true);
    try {
      await adeApi.setAutoResumeOnQuota(enabled);
    } finally {
      setTogglingAutoResume(false);
    }
  };

  const runtimeMap = useMemo(
    () => new Map(ade.runtimes.map((r) => [r.provider, r])),
    [ade.runtimes],
  );

  const activeRunByAgent = useMemo(() => {
    const map = new Map<string, (typeof ade.runs)[number]>();
    for (const r of ade.runs) {
      if (r.status === "running") {
        map.set(r.agentId, r);
      }
    }
    return map;
  }, [ade.runs]);

  const openNewAgent = () => {
    const firstOnline =
      ade.runtimes.find((r) => r.available)?.provider ?? "cursor";
    setEditing({
      id: null,
      name: "",
      role: "研发 Agent",
      provider: firstOnline,
      avatarColor: "sky",
      instructions: "",
      model: "",
      customCommand: "",
      extraArgs: "",
      autoMoveToReview: true,
    });
  };

  const openEditAgent = (a: AgentProfile) => {
    setEditing({
      id: a.id,
      name: a.name,
      role: a.role,
      provider: a.provider,
      avatarColor: a.avatarColor,
      instructions: a.instructions,
      model: a.model,
      customCommand: a.customCommand,
      extraArgs: a.extraArgs,
      autoMoveToReview: a.autoMoveToReview,
    });
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editing || !editing.name.trim()) return;
    setSaving(true);
    try {
      await onSaveAgent(editing);
      setEditing(null);
    } finally {
      setSaving(false);
    }
  };

  const handleHandoffChange = (status: IssueStatus, agentId: string) => {
    const next: Partial<Record<IssueStatus, string>> = { ...ade.handoffs };
    if (!agentId) {
      delete next[status];
    } else {
      next[status] = agentId;
    }
    void onSetHandoffs(next);
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-5">
      <div className="mx-auto max-w-6xl space-y-6">
        {/* Page Header */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-zinc-100">
              Agent 团队与全局角色
            </h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              每个 Agent 是与工作空间解耦的通用角色，自动适用于全部本地项目，并在派发到 SSH / Codex Cloud 项目时自动绑定对应环境
            </p>
          </div>
          <div className="flex items-center gap-2">
            {onOpenProjects && (
              <button
                type="button"
                onClick={onOpenProjects}
                className="flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
              >
                <FolderGit2 className="h-3.5 w-3.5 text-sky-400" />
                管理项目 / SSH / 云环境
              </button>
            )}
            <button
              type="button"
              onClick={onRefresh}
              disabled={refreshing}
              className="flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`}
              />
              重新探测本地 CLI
            </button>
            <button
              type="button"
              onClick={openNewAgent}
              className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-3.5 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
            >
              <Plus className="h-3.5 w-3.5" />
              新建 Agent
            </button>
          </div>
        </div>

        {/* Decoupled Environment Notice */}
        <div className="flex flex-wrap items-center justify-between gap-2 rounded-xl border border-sky-500/20 bg-sky-500/[0.05] px-3.5 py-2.5 text-xs text-zinc-300">
          <div className="flex items-center gap-2">
            <FolderGit2 className="h-4 w-4 shrink-0 text-sky-400" />
            <span>
              SSH 远程主机与 OpenAI Codex Cloud 云环境已收口至{" "}
              <strong className="text-zinc-100">「项目」</strong>{" "}
              管理；这里的通用 Agent 可跨所有本地与 SSH 项目复用，Codex 角色可同时用于 Codex Cloud 项目。
            </span>
          </div>
          {onOpenProjects && (
            <button
              type="button"
              onClick={onOpenProjects}
              className="shrink-0 rounded-md bg-sky-500/15 px-2.5 py-1 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/30 transition hover:bg-sky-500/25"
            >
              前往项目视图 →
            </button>
          )}
        </div>

        {/* Section 1: Local Runtimes Discovery & Auto-Update */}
        <section className="space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
              <Cpu className="h-3.5 w-3.5 text-sky-400" />
              <span>本机可用运行时（自动探测与更新）</span>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1 text-[11px] text-zinc-300 select-none hover:border-zinc-700">
                <input
                  type="checkbox"
                  checked={ade.autoUpdateRuntimes}
                  disabled={togglingAutoUpdate}
                  onChange={(e) => void handleToggleAutoUpdate(e.target.checked)}
                  className="h-3.5 w-3.5 accent-sky-500"
                />
                <span>启动时自动检查并更新</span>
              </label>

              <label
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1 text-[11px] text-zinc-300 select-none hover:border-zinc-700"
                title="当 Agent 因 5 小时滚动窗口或速率限制中断时，自动解析重置时间并在冷却结束后续接会话继续执行（最多 3 次，超过 6 小时周上限跳过等待）"
              >
                <input
                  type="checkbox"
                  checked={ade.autoResumeOnQuota}
                  disabled={togglingAutoResume}
                  onChange={(e) => void handleToggleAutoResume(e.target.checked)}
                  className="h-3.5 w-3.5 accent-amber-500"
                />
                <span>额度耗尽自动等待续跑</span>
              </label>

              <button
                type="button"
                disabled={anyRuntimeBusy}
                onClick={() => void handleCheckAllRuntimes(false)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 px-2.5 py-1 text-[11px] font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 disabled:opacity-45"
                title="检查所有已安装 Agent CLI 是否有新版本"
              >
                <RefreshCw
                  className={`h-3 w-3 ${anyRuntimeBusy ? "animate-spin" : ""}`}
                />
                检查更新
              </button>

              <button
                type="button"
                disabled={anyRuntimeBusy}
                onClick={() => void handleCheckAllRuntimes(true)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-sky-500/15 px-2.5 py-1 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25 disabled:opacity-45"
                title="立即更新本机所有已安装的 Agent CLI"
              >
                <Download className="h-3 w-3" />
                全部更新
              </button>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {ade.runtimes.map((rt) => {
              const upd: RuntimeUpdateInfo | undefined = runtimeUpdateMap.get(
                rt.provider,
              );
              const isBusy =
                upd?.state === "checking" || upd?.state === "updating";
              const versionText =
                upd?.currentVersion ??
                (rt.versionHint && rt.versionHint !== "本地已就绪"
                  ? rt.versionHint
                  : null);

              return (
                <div
                  key={rt.provider}
                  className={`flex flex-col justify-between gap-2 rounded-xl border p-3 ${
                    rt.available
                      ? "border-emerald-500/25 bg-emerald-500/[0.04]"
                      : "border-zinc-800/80 bg-zinc-900/40 opacity-75"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-xs font-semibold text-zinc-100">
                          {rt.displayName}
                        </span>
                        <span
                          className={`rounded px-1.5 py-0.5 font-mono text-[10px] ${
                            rt.available
                              ? "bg-emerald-500/15 text-emerald-300"
                              : "bg-zinc-800 text-zinc-500"
                          }`}
                        >
                          {rt.available ? "在线" : "未检测到"}
                        </span>
                        {versionText && (
                          <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300 ring-1 ring-zinc-800">
                            {versionText}
                          </span>
                        )}
                      </div>
                      <p
                        className="mt-1 truncate font-mono text-[10px] text-zinc-500"
                        title={rt.resolvedPath ?? rt.commandName}
                      >
                        {rt.resolvedPath ?? `CLI: ${rt.commandName}`}
                      </p>
                    </div>
                    {rt.available ? (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void handleUpdateSingleRuntime(rt.provider)}
                        title={`手动更新 ${rt.displayName}`}
                        className="inline-flex shrink-0 items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10px] font-medium text-sky-300 ring-1 ring-zinc-800 transition hover:bg-sky-500/15 hover:ring-sky-500/35 disabled:opacity-50"
                      >
                        {isBusy ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <ArrowUpCircle className="h-3 w-3" />
                        )}
                        {upd?.state === "updating"
                          ? "更新中"
                          : upd?.state === "checking"
                            ? "检查中"
                            : "更新"}
                      </button>
                    ) : (
                      <XCircle className="h-4 w-4 shrink-0 text-zinc-600" />
                    )}
                  </div>

                  {rt.available && upd && upd.state !== "idle" && (
                    <div className="flex items-center justify-between gap-2 border-t border-zinc-800/60 pt-1.5 text-[10px]">
                      <span
                        className={`truncate ${
                          upd.state === "updated"
                            ? "text-emerald-300"
                            : upd.state === "update_available"
                              ? "text-amber-300"
                              : upd.state === "failed"
                                ? "text-rose-300"
                                : upd.state === "checking" ||
                                    upd.state === "updating"
                                  ? "text-sky-300"
                                  : "text-zinc-400"
                        }`}
                        title={upd.message ?? undefined}
                      >
                        {upd.message ??
                          (upd.state === "up_to_date" ? "已是最新版本" : "")}
                      </span>
                      {upd.state === "up_to_date" && (
                        <CheckCircle2 className="h-3 w-3 shrink-0 text-emerald-400" />
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </section>

        {/* Section 2: Agent Teammates */}
        <section className="space-y-2.5">
          <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
            <Bot className="h-3.5 w-3.5 text-violet-400" />
            <span>全局 Agent 角色 ({ade.agents.length})</span>
          </div>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
            {ade.agents.map((agent) => {
              const rt = runtimeMap.get(agent.provider);
              const online =
                agent.provider === "custom"
                  ? Boolean(agent.customCommand.trim())
                  : Boolean(rt?.available);
              const running = activeRunByAgent.get(agent.id);
              const providerMeta = PROVIDER_META[agent.provider];

              return (
                <div
                  key={agent.id}
                  className="flex flex-col justify-between rounded-2xl border border-zinc-800/90 bg-zinc-900/60 p-4 transition hover:border-zinc-700"
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-2.5">
                        <AgentAvatar
                          agent={agent}
                          size="md"
                          working={Boolean(running)}
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <h3 className="truncate text-sm font-semibold text-zinc-100">
                              {agent.name}
                            </h3>
                            <span
                              className={`h-2 w-2 rounded-full ${
                                online ? "bg-emerald-400" : "bg-zinc-600"
                              }`}
                              title={online ? "本机运行时就绪" : "本机运行时未检测到（可用于 SSH 项目）"}
                            />
                          </div>
                          <p className="truncate text-[11px] text-zinc-400">
                            {agent.role || "研发 Agent"}
                          </p>
                        </div>
                      </div>

                      <div className="flex items-center gap-1">
                        <button
                          type="button"
                          onClick={() => openEditAgent(agent)}
                          title="编辑 Agent"
                          className="rounded-md p-1.5 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
                        >
                          <Edit3 className="h-3.5 w-3.5" />
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            if (
                              window.confirm(`确定删除 Agent「${agent.name}」吗？`)
                            ) {
                              void onDeleteAgent(agent.id);
                            }
                          }}
                          title="删除 Agent"
                          className="rounded-md p-1.5 text-zinc-500 hover:bg-rose-500/15 hover:text-rose-300"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>

                    <div className="mt-3 flex flex-wrap items-center gap-1.5">
                      <span
                        className={`rounded-md px-1.5 py-0.5 text-[10px] font-medium ${providerMeta.badgeClass}`}
                      >
                        {providerMeta.label}
                      </span>
                      <span className="rounded-md bg-zinc-800/80 px-1.5 py-0.5 text-[10px] text-zinc-400">
                        {agent.provider === "codex"
                          ? "本地 / SSH / Cloud 通用"
                          : "本地 / SSH 通用"}
                      </span>
                      {agent.model && (
                        <span className="rounded-md bg-zinc-800 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300">
                          {agent.model}
                        </span>
                      )}
                      {(() => {
                        const eff = effortSettings(agent.provider, agent.extraArgs).value;
                        if (!eff) return null;
                        return (
                          <span className="rounded-md bg-indigo-500/15 px-1.5 py-0.5 font-mono text-[10px] text-indigo-300 ring-1 ring-indigo-500/30">
                            effort: {eff}
                          </span>
                        );
                      })()}
                      {agent.provider === "codex" && (() => {
                        const { value, labels } = speedSettings(agent.extraArgs);
                        return value && (
                          <span className="rounded-md bg-sky-500/10 px-1.5 py-0.5 text-[10px] text-sky-300">
                            {labels[value]} · 本地 / SSH
                          </span>
                        );
                      })()}
                      {agent.autoMoveToReview && (
                        <span className="rounded-md bg-zinc-800/80 px-1.5 py-0.5 text-[10px] text-zinc-400">
                          完成后自动 → Review
                        </span>
                      )}
                    </div>

                    {agent.instructions.trim() && (
                      <p className="mt-2.5 line-clamp-3 text-xs leading-relaxed text-zinc-400">
                        {agent.instructions}
                      </p>
                    )}
                  </div>

                  {running && (
                    <button
                      type="button"
                      onClick={() => onOpenIssue(running.issueId)}
                      className="mt-3 flex items-center justify-between rounded-lg bg-sky-500/15 px-2.5 py-1.5 text-xs text-sky-300 ring-1 ring-sky-500/35 hover:bg-sky-500/25"
                    >
                      <span className="flex items-center gap-1.5">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        正在执行 {running.issueIdentifier}
                      </span>
                      <span className="text-[10px] underline">查看</span>
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </section>

        {/* Section 3: Workflow Column Handoffs */}
        <section className="space-y-2.5">
          <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
            <GitMerge className="h-3.5 w-3.5 text-amber-400" />
            <span>工作流列交接规则（Workflow Handoffs）</span>
          </div>
          <div className="rounded-2xl border border-zinc-800/90 bg-zinc-900/40 p-4">
            <p className="mb-3 text-xs text-zinc-400">
              为看板状态列绑定默认接手 Agent：当 Issue 拖入该列时，自动交接负责人（开启「自动派发」时还会自动启动该 Agent）。
            </p>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
              {BUILT_IN_STATUS_ORDER.filter(
                (s) => s !== "backlog" && s !== "cancelled" && s !== "done",
              ).map((status) => (
                <label
                  key={status}
                  className="flex flex-col gap-1.5 rounded-xl border border-zinc-800/80 bg-zinc-950/80 p-3"
                >
                  <div className="flex items-center gap-1.5 text-xs font-medium text-zinc-200">
                    <StatusIcon status={status} />
                    <span>{STATUS_META[status].label}</span>
                    <span className="text-[11px] text-zinc-500">
                      {STATUS_META[status].zhLabel}
                    </span>
                  </div>
                  <select
                    value={ade.handoffs[status] ?? ""}
                    onChange={(e) =>
                      handleHandoffChange(status, e.target.value)
                    }
                    className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
                  >
                    <option value="">不自动交接</option>
                    {ade.agents.map((a) => (
                      <option key={a.id} value={a.id}>
                        🤖 {a.name}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
          </div>
        </section>

        {/* Section 4: Recent Agent Runs */}
        {ade.runs.length > 0 && (
          <section className="space-y-2.5">
            <div className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
              近期运行记录 ({ade.runs.length})
            </div>
            <div className="overflow-hidden rounded-2xl border border-zinc-800/90 bg-zinc-900/40">
              <div className="divide-y divide-zinc-800/70">
                {ade.runs.slice(0, 12).map((run) => {
                  const runWs = run.workspaceId
                    ? workspaceMap.get(run.workspaceId)
                    : undefined;
                  return (
                    <div
                      key={run.runId}
                      onClick={() => onOpenIssue(run.issueId)}
                      className="flex cursor-pointer items-center justify-between gap-3 px-4 py-2.5 text-xs transition hover:bg-zinc-900/80"
                    >
                      <div className="flex min-w-0 items-center gap-2.5">
                        <span className="rounded bg-zinc-800 px-1.5 py-0.5 font-mono text-[11px] text-sky-300">
                          {run.issueIdentifier}
                        </span>
                        {runWs && (
                          <span
                            className={`inline-flex max-w-[110px] items-center gap-1 truncate rounded px-1.5 py-0.5 text-[10px] font-medium ring-1 ${getWorkspaceColorMeta(runWs.color).pill}`}
                          >
                            <span
                              className={`h-1.5 w-1.5 shrink-0 rounded-full ${getWorkspaceColorMeta(runWs.color).dot}`}
                            />
                            <span className="truncate">{runWs.name}</span>
                          </span>
                        )}
                        <span className="font-medium text-zinc-200">
                          {run.agentName}
                        </span>
                        <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-500">
                          {run.provider} · {run.trigger}
                        </span>
                      </div>
                      <div className="flex shrink-0 items-center gap-3 text-[11px] text-zinc-500">
                        <span>{run.changedFiles.length} 文件变更</span>
                        <span className="font-mono">
                          {formatDurationMs(run.startedAtMs, run.endedAtMs)}
                        </span>
                        <span>{formatRelativeTime(run.startedAtMs)}</span>
                        <span
                          className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                            run.status === "succeeded"
                              ? "bg-emerald-500/15 text-emerald-300"
                              : run.status === "running"
                                ? "bg-sky-500/15 text-sky-300"
                                : run.status === "failed"
                                  ? "bg-rose-500/15 text-rose-300"
                                  : "bg-zinc-800 text-zinc-400"
                          }`}
                        >
                          {run.status}
                        </span>
                      </div>
                    </div>
                  );
                })}
              </div>
            </div>
          </section>
        )}
      </div>

      {/* Create / Edit Agent Modal */}
      {editing && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
          <form
            onSubmit={handleSave}
            className="max-h-[90vh] w-full max-w-xl overflow-y-auto rounded-2xl border border-zinc-800 bg-zinc-950 p-5 shadow-2xl"
          >
            <div className="flex items-start justify-between gap-3">
              <div>
                <h3 className="text-sm font-semibold text-zinc-100">
                  {editing.id ? "编辑全局 Agent 角色" : "新建全局 Agent 角色"}
                </h3>
                <p className="mt-0.5 text-xs text-zinc-400">
                  配置角色名称、CLI 提供商与模型；执行环境（本地路径 / SSH / Codex Cloud）由每个项目单独决定
                </p>
              </div>
              <button
                type="button"
                onClick={() => setEditing(null)}
                className="rounded-md p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="mt-4 space-y-3">
              <div className="grid grid-cols-2 gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">名称</span>
                  <input
                    type="text"
                    required
                    value={editing.name}
                    onChange={(e) =>
                      setEditing({ ...editing, name: e.target.value })
                    }
                    placeholder="例如：Coder"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">职责定位</span>
                  <input
                    type="text"
                    value={editing.role}
                    onChange={(e) =>
                      setEditing({ ...editing, role: e.target.value })
                    }
                    placeholder="例如：TS / Gameplay 开发"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
              </div>

              <div className="grid grid-cols-2 items-start gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">CLI 提供商</span>
                  <select
                    value={editing.provider}
                    onChange={(e) => {
                      const nextProvider = e.target.value as AgentProvider;
                      setEditing({
                        ...editing,
                        provider: nextProvider,
                        extraArgs: clearProviderOptions(
                          editing.provider,
                          editing.extraArgs,
                        ),
                        model:
                          nextProvider === editing.provider
                            ? editing.model
                            : "",
                      });
                    }}
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  >
                    {PROVIDERS.map((p) => {
                      const online = runtimeMap.get(p)?.available;
                      const suffix =
                        p !== "custom"
                          ? online
                            ? " (在线)"
                            : " (离线)"
                          : "";
                      return (
                        <option key={p} value={p}>
                          {PROVIDER_META[p].label}
                          {suffix}
                        </option>
                      );
                    })}
                  </select>
                </label>

                <ModelPicker
                  provider={editing.provider}
                  customCommand={editing.customCommand ?? ""}
                  value={editing.model ?? ""}
                  onChange={(model) => setEditing({ ...editing, model })}
                  onCatalogChange={setActiveModelCatalog}
                />

                {(() => {
                  const catalogMatches =
                    activeModelCatalog?.provider === editing.provider
                      ? activeModelCatalog
                      : null;
                  const targetModelId =
                    editing.model?.trim() || catalogMatches?.currentModelId || "";
                  const selectedModelMeta =
                    catalogMatches?.models.find((m) => m.id === targetModelId) ?? null;
                  const effort = effortSettings(
                    editing.provider,
                    editing.extraArgs,
                    selectedModelMeta,
                  );
                  if (!effort.levels.length) return null;
                  return (
                    <label className="space-y-1">
                      <span className="text-xs text-zinc-300">推理强度（Effort）</span>
                      <select
                        className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                        value={effort.value}
                        onChange={(e) =>
                          setEditing({
                            ...editing,
                            extraArgs: effort.apply(e.target.value),
                          })
                        }
                      >
                        <option value="">
                          {editing.provider === "codex"
                            ? "跟随会话或运行环境"
                            : "模型默认"}
                        </option>
                        {effort.levels.map((level) => (
                          <option key={level} value={level}>
                            {level}
                          </option>
                        ))}
                      </select>
                    </label>
                  );
                })()}
                {speed && (
                  <label className="space-y-1">
                    <span className="text-xs text-zinc-300">速度（本地 / SSH）</span>
                    <select
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                      value={speed.value}
                      onChange={(e) => setEditing({ ...editing, extraArgs: speed.apply(e.target.value) })}
                    >
                      <option value="">跟随会话或运行环境</option>
                      {Object.entries(speed.labels).map(([value, label]) => (
                        <option key={value} value={value}>{label}</option>
                      ))}
                    </select>
                  </label>
                )}
              </div>
              {speed && (
                <p className="text-xs leading-5 text-zinc-400">
                  Codex Cloud 新建和续聊都会使用选定的推理强度。当前 Cloud CLI 不支持指定速度。
                  {speed.value === "fast" && " Fast 可能消耗更多额度。"}
                </p>
              )}

              {editing.provider === "custom" && (
                <label className="block space-y-1">
                  <span className="text-xs text-zinc-300">自定义 CLI 命令</span>
                  <input
                    type="text"
                    required
                    value={editing.customCommand ?? ""}
                    onChange={(e) =>
                      setEditing({ ...editing, customCommand: e.target.value })
                    }
                    placeholder="例如：python D:\\Tools\\my_agent.py"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
              )}

              <div className="grid grid-cols-2 gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">附加 CLI 参数</span>
                  <input
                    type="text"
                    value={editing.extraArgs ?? ""}
                    onChange={(e) =>
                      setEditing({ ...editing, extraArgs: e.target.value })
                    }
                    placeholder="可选，如 --mode=plan"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>

                <div className="space-y-1">
                  <span className="text-xs text-zinc-300">头像主题色</span>
                  <div className="flex items-center gap-1.5 pt-1">
                    {AVATAR_COLORS.map((c) => {
                      const pal = AVATAR_COLOR_MAP[c];
                      const active = editing.avatarColor === c;
                      return (
                        <button
                          key={c}
                          type="button"
                          onClick={() =>
                            setEditing({ ...editing, avatarColor: c })
                          }
                          className={`h-6 w-6 rounded-md ring-1 ${pal.bg} ${pal.ring} ${
                            active ? "scale-110 ring-2 ring-white" : "opacity-75"
                          }`}
                        />
                      );
                    })}
                  </div>
                </div>
              </div>

              <label className="block space-y-1">
                <span className="text-xs text-zinc-300">
                  附加指令（可选）
                </span>
                <textarea
                  rows={3}
                  value={editing.instructions}
                  onChange={(e) =>
                    setEditing({ ...editing, instructions: e.target.value })
                  }
                  placeholder="默认留空即可（Agent CLI 已自带系统提示词与项目规则）；仅在需要额外约束时填写..."
                  className="w-full resize-none rounded-xl border border-zinc-800 bg-zinc-900 px-3 py-2 text-xs leading-relaxed text-zinc-200 outline-none focus:border-sky-500"
                />
              </label>

              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-zinc-800 bg-zinc-900/60 px-3 py-2 text-xs text-zinc-200">
                <span>执行成功后自动将 Issue 从 In Progress 移至 In Review</span>
                <input
                  type="checkbox"
                  checked={editing.autoMoveToReview ?? true}
                  onChange={(e) =>
                    setEditing({
                      ...editing,
                      autoMoveToReview: e.target.checked,
                    })
                  }
                  className="h-4 w-4 accent-sky-500"
                />
              </label>
            </div>

            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setEditing(null)}
                className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
              >
                取消
              </button>
              <button
                type="submit"
                disabled={saving || !editing.name.trim()}
                className="rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400 disabled:opacity-50"
              >
                {saving ? "保存中..." : "保存 Agent"}
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}
