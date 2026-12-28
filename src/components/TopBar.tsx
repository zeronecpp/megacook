import { useEffect, useState, type MouseEvent } from "react";
import { getCurrentWindow } from "@tauri-apps/api/window";
import {
  AlertTriangle,
  ArrowUpCircle,
  Bot,
  Database,
  DownloadCloud,
  FolderOpen,
  GitBranch,
  Loader2,
  Minus,
  RefreshCw,
  Rocket,
  Settings,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import type {
  AgentRun,
  RuntimeUpdateInfo,
  TaskRunSummary,
  WorkspaceEntry,
  WorkspaceSnapshot,
} from "../types";
import { isTauriRuntime } from "../api/tauri";

interface TopBarProps {
  snapshot: WorkspaceSnapshot | null;
  localWorkspaces?: WorkspaceEntry[];
  activeWorkspaceId?: string | null;
  onSelectLocalWorkspace?: (workspaceId: string) => void;
  refreshing: boolean;
  activeTaskRuns: TaskRunSummary[];
  activeAgentRuns: AgentRun[];
  onlineRuntimeCount: number;
  runtimeUpdates: RuntimeUpdateInfo[];
  compileBeforeLaunch: boolean;
  onToggleCompileBeforeLaunch: () => void;
  onRunTask: (taskId: string, params?: Record<string, string>) => void;
  onCancelTaskRun: (runId: string) => void;
  onInspectTaskRun: (runId: string) => void;
  onRefresh: () => void;
  onOpenSettings: () => void;
  onOpenFolder: (path: string) => void;
  onJumpToActiveAgentRun: (issueId: string) => void;
  onOpenAgents: () => void;
  onToggleSvnConflicts: () => void;
}

export function TopBar({
  snapshot,
  localWorkspaces = [],
  activeWorkspaceId,
  onSelectLocalWorkspace,
  refreshing,
  activeTaskRuns,
  activeAgentRuns,
  onlineRuntimeCount,
  runtimeUpdates,
  compileBeforeLaunch,
  onToggleCompileBeforeLaunch,
  onRunTask,
  onCancelTaskRun,
  onInspectTaskRun,
  onRefresh,
  onOpenSettings,
  onOpenFolder,
  onJumpToActiveAgentRun,
  onOpenAgents,
  onToggleSvnConflicts,
}: TopBarProps) {
  const updatingCount = runtimeUpdates.filter(
    (u) => u.state === "updating" || u.state === "checking",
  ).length;
  const updatedCount = runtimeUpdates.filter((u) => u.state === "updated").length;
  const availableUpdateCount = runtimeUpdates.filter(
    (u) => u.state === "update_available",
  ).length;
  const hasEngine = Boolean(snapshot?.health.hasUproject);
  const healthy = snapshot
    ? hasEngine
      ? snapshot.health.hasUnrealEditor && snapshot.health.hasUbt
      : Boolean(snapshot.projectRoot)
    : true;
  const appTitle = snapshot?.projectConfig?.appTitle || "MegaCook";
  const uprojectLabel = snapshot?.uprojectName || "项目工程";
  const editorTargetLabel =
    snapshot?.projectConfig?.engine?.editorTarget ||
    (snapshot?.uprojectName
      ? `${snapshot.uprojectName.replace(/\.uproject$/i, "")}Editor`
      : "Editor");

  const vcsRun = activeTaskRuns.find((r) =>
    ["sync-all", "git-pull", "svn-update", "pipeline-full"].includes(r.taskId),
  );
  const launchRun = activeTaskRuns.find((r) =>
    ["launch-editor", "build-editor", "pipeline-full"].includes(r.taskId),
  );
  const editorRunning = Boolean(snapshot?.health.editorRunning);
  const inTauri = isTauriRuntime();
  const [isMaximized, setIsMaximized] = useState(false);

  useEffect(() => {
    if (!inTauri) return;
    const win = getCurrentWindow();
    let active = true;
    void win
      .isMaximized()
      .then((max) => {
        if (active) setIsMaximized(max);
      })
      .catch(() => {});

    let unlisten: (() => void) | undefined;
    void win
      .onResized(() => {
        void win
          .isMaximized()
          .then((max) => {
            if (active) setIsMaximized(max);
          })
          .catch(() => {});
      })
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => {});

    return () => {
      active = false;
      unlisten?.();
    };
  }, [inTauri]);

  const handleHeaderMouseDown = (e: MouseEvent<HTMLElement>) => {
    if (!inTauri || e.buttons !== 1) return;
    const target = e.target as HTMLElement | null;
    if (target?.closest("button, a, input, select, textarea, [data-no-drag]")) {
      return;
    }
    const win = getCurrentWindow();
    if (e.detail === 2) {
      void win.toggleMaximize().catch(() => {});
    } else {
      void win.startDragging().catch(() => {});
    }
  };

  return (
    <header
      onMouseDown={handleHeaderMouseDown}
      className={`flex h-13 shrink-0 select-none items-center justify-between gap-3 border-b border-zinc-800/90 bg-zinc-950/95 pl-4 ${
        inTauri ? "pr-0" : "pr-4"
      }`}
    >
      {/* Left: Brand & Project Path */}
      <div className="flex min-w-0 items-center gap-3">
        <div className="flex h-8 w-8 shrink-0 items-center justify-center rounded-lg bg-gradient-to-br from-sky-500/25 via-indigo-500/25 to-violet-500/25 ring-1 ring-sky-400/35">
          <Sparkles className="h-4 w-4 text-sky-400" />
        </div>
        <div className="min-w-0">
          <div className="flex items-center gap-2">
            <h1 className="truncate text-sm font-semibold tracking-tight text-zinc-100">
              {appTitle}
            </h1>
            <span className="rounded bg-sky-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-sky-300 ring-1 ring-sky-500/30">
              ADE
            </span>
            {localWorkspaces.length > 1 && onSelectLocalWorkspace && (
              <select
                value={activeWorkspaceId ?? snapshot?.workspaceId ?? localWorkspaces[0]?.id ?? ""}
                onChange={(e) => onSelectLocalWorkspace(e.target.value)}
                title="切换当前工具栏与工程面板对应的本地工作空间"
                className="max-w-40 rounded-md border border-zinc-800 bg-zinc-900 px-2 py-0.5 text-[11px] font-medium text-zinc-200 outline-none focus:border-sky-500"
              >
                {localWorkspaces.map((w) => (
                  <option key={w.id} value={w.id}>
                    {w.name}
                  </option>
                ))}
              </select>
            )}
            {!isTauriRuntime() && (
              <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/30">
                浏览器预览
              </span>
            )}
          </div>
          {snapshot && (
            <p className="truncate font-mono text-[11px] text-zinc-500">
              {snapshot.projectRoot || "未配置项目根目录"}
              {snapshot.ueRoot && (
                <>
                  <span className="mx-1.5 text-zinc-700">·</span>
                  UE: {snapshot.ueRoot}
                </>
              )}
            </p>
          )}
        </div>
      </div>

      {/* Center: Always-available Quick Actions (Sync All + Launch Editor with Compile Switch) */}
      <div className="flex shrink-0 items-center gap-2">
        {/* Quick Action 1: Full Sync (Git / SVN) */}
        {(snapshot?.health.hasGit || snapshot?.health.hasSvn) && (
          vcsRun ? (
            <div className="flex items-center overflow-hidden rounded-md bg-emerald-500/15 ring-1 ring-emerald-500/40">
              <button
                onClick={() => onInspectTaskRun(vcsRun.runId)}
                className="flex items-center gap-1.5 px-2.5 py-1 text-xs font-medium text-emerald-200 transition hover:bg-emerald-500/20"
                title={`正在执行 ${vcsRun.taskName}（${vcsRun.currentStepLabel}），点击查看实时日志`}
              >
                <Loader2 className="h-3.5 w-3.5 animate-spin text-emerald-400" />
                <span>拉取中</span>
              </button>
              <button
                onClick={() => onCancelTaskRun(vcsRun.runId)}
                className="flex items-center justify-center border-l border-emerald-500/30 px-1.5 py-1 text-rose-300 transition hover:bg-rose-500/25 hover:text-rose-200"
                title={`停止 ${vcsRun.taskName}`}
              >
                <Square className="h-3 w-3 fill-current" />
              </button>
            </div>
          ) : (
            <button
              onClick={() => onRunTask("sync-all")}
              className="flex items-center gap-1.5 rounded-md bg-emerald-500/15 px-2.5 py-1 text-xs font-medium text-emerald-200 ring-1 ring-emerald-500/35 transition hover:bg-emerald-500/25"
              title={
                snapshot?.health.hasSvn
                  ? "全量拉取：依次执行 git pull --autostash 与 svn update"
                  : "拉取最新代码：执行 git pull --autostash"
              }
            >
              <DownloadCloud className="h-3.5 w-3.5 text-emerald-400" />
              <span>{snapshot?.health.hasSvn ? "全量拉取" : "拉取代码"}</span>
            </button>
          )
        )}

        {/* Quick Action 2: Launch Editor + Compile Switch (shown for UE projects) */}
        {hasEngine && (
          <div className="flex items-center overflow-hidden rounded-md bg-zinc-900/90 ring-1 ring-violet-500/35">
            {launchRun ? (
              <>
                <button
                  onClick={() => onInspectTaskRun(launchRun.runId)}
                  className="flex items-center gap-1.5 bg-violet-500/15 px-2.5 py-1 text-xs font-medium text-violet-200 transition hover:bg-violet-500/25"
                  title={`正在执行 ${launchRun.taskName}（${launchRun.currentStepLabel}），点击查看实时日志`}
                >
                  <Loader2 className="h-3.5 w-3.5 animate-spin text-violet-400" />
                  <span>{launchRun.taskId === "build-editor" ? "编译中" : "启动中"}</span>
                </button>
                <button
                  onClick={() => onCancelTaskRun(launchRun.runId)}
                  className="flex items-center justify-center border-l border-violet-500/30 px-1.5 py-1 text-rose-300 transition hover:bg-rose-500/25 hover:text-rose-200"
                  title={`停止 ${launchRun.taskName}`}
                >
                  <Square className="h-3 w-3 fill-current" />
                </button>
              </>
            ) : (
              <button
                onClick={() =>
                  onRunTask("launch-editor", {
                    compile: String(compileBeforeLaunch),
                  })
                }
                className="flex items-center gap-1.5 bg-violet-500/15 px-2.5 py-1 text-xs font-medium text-violet-200 transition hover:bg-violet-500/25"
                title={
                  compileBeforeLaunch
                    ? editorRunning
                      ? `先编译 ${editorTargetLabel} 再启动 UnrealEditor（注意：检测到编辑器正在运行，编译 C++ 可能出现 DLL 占用）`
                      : `先通过 UBT 编译 ${editorTargetLabel}，成功后启动 UnrealEditor`
                    : editorRunning
                      ? "启动 UnrealEditor（当前已有编辑器进程在运行）"
                      : `直接启动 UnrealEditor 打开 ${uprojectLabel}`
                }
              >
                {editorRunning ? (
                  <span className="h-1.5 w-1.5 animate-pulse rounded-full bg-amber-400" />
                ) : (
                  <Rocket className="h-3.5 w-3.5 text-violet-400" />
                )}
                <span>{compileBeforeLaunch ? "编译并启动" : "启动 Editor"}</span>
              </button>
            )}

            <button
              type="button"
              role="switch"
              aria-checked={compileBeforeLaunch}
              disabled={Boolean(launchRun)}
              onClick={onToggleCompileBeforeLaunch}
              className={`flex items-center gap-1.5 border-l border-zinc-800 px-2 py-1 text-[11px] font-medium transition disabled:opacity-40 ${
                compileBeforeLaunch
                  ? "bg-amber-500/20 text-amber-200 hover:bg-amber-500/30"
                  : "bg-zinc-900 text-zinc-400 hover:bg-zinc-800 hover:text-zinc-200"
              }`}
              title={`开启后，启动编辑器前会先通过 UBT 编译 ${editorTargetLabel}`}
            >
              <span
                className={`inline-flex h-3 w-5 items-center rounded-full p-0.5 transition-colors ${
                  compileBeforeLaunch ? "bg-amber-400" : "bg-zinc-600"
                }`}
              >
                <span
                  className={`h-2 w-2 rounded-full bg-zinc-950 transition-transform ${
                    compileBeforeLaunch ? "translate-x-2" : "translate-x-0"
                  }`}
                />
              </span>
              <span>编译</span>
            </button>
          </div>
        )}
      </div>

      {/* Right: Live Agent Presence + VCS & Editor Status Pills */}
      <div className="flex shrink-0 items-center gap-2">
        {activeAgentRuns.length > 0 ? (
          <button
            onClick={() => onJumpToActiveAgentRun(activeAgentRuns[0].issueId)}
            className="flex items-center gap-1.5 rounded-md bg-sky-500/15 px-2.5 py-1 text-xs font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25"
            title={`正在执行: ${activeAgentRuns.map((r) => `${r.agentName} (${r.issueIdentifier})`).join(", ")}`}
          >
            <span className="h-1.5 w-1.5 animate-ping rounded-full bg-sky-400" />
            <span>
              {activeAgentRuns[0].agentName} · {activeAgentRuns[0].issueIdentifier}
              {activeAgentRuns.length > 1 ? ` +${activeAgentRuns.length - 1}` : ""}
            </span>
          </button>
        ) : updatingCount > 0 ? (
          <button
            onClick={onOpenAgents}
            className="hidden items-center gap-1.5 rounded-md bg-sky-500/15 px-2.5 py-1 text-xs text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25 lg:flex"
            title="正在检查或自动更新本机 Agent CLI，点击查看详情"
          >
            <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />
            <span>正在检查/更新 Agent ({updatingCount})</span>
          </button>
        ) : availableUpdateCount > 0 ? (
          <button
            onClick={onOpenAgents}
            className="hidden items-center gap-1.5 rounded-md bg-amber-500/15 px-2.5 py-1 text-xs text-amber-300 ring-1 ring-amber-500/35 transition hover:bg-amber-500/25 lg:flex"
            title="检测到新版本 Agent CLI，点击前往更新"
          >
            <ArrowUpCircle className="h-3.5 w-3.5 text-amber-400" />
            <span>{availableUpdateCount} 个 Agent 可更新</span>
          </button>
        ) : updatedCount > 0 ? (
          <button
            onClick={onOpenAgents}
            className="hidden items-center gap-1.5 rounded-md bg-emerald-500/15 px-2.5 py-1 text-xs text-emerald-300 ring-1 ring-emerald-500/35 transition hover:bg-emerald-500/25 lg:flex"
            title="已自动更新 Agent CLI 至最新版本"
          >
            <ArrowUpCircle className="h-3.5 w-3.5 text-emerald-400" />
            <span>已更新 {updatedCount} 个 Agent</span>
          </button>
        ) : (
          <button
            onClick={onOpenAgents}
            className="hidden items-center gap-1.5 rounded-md bg-zinc-900 px-2.5 py-1 text-xs text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 xl:flex"
            title="查看本地 Agent 运行时状态"
          >
            <Bot className="h-3.5 w-3.5 text-sky-400" />
            <span>{onlineRuntimeCount} 运行时在线</span>
          </button>
        )}

        {snapshot && !healthy && (
          <button
            onClick={onOpenSettings}
            className="flex items-center gap-1.5 rounded-md bg-rose-500/15 px-2.5 py-1 text-xs font-medium text-rose-300 ring-1 ring-rose-500/30 transition hover:bg-rose-500/25"
            title="点击检查项目与引擎路径配置"
          >
            <AlertTriangle className="h-3.5 w-3.5" />
            路径异常
          </button>
        )}

        {snapshot?.git.available && (
          <div
            className="hidden items-center gap-1.5 rounded-md bg-zinc-900 px-2.5 py-1 text-xs text-zinc-300 ring-1 ring-zinc-800 xl:flex"
            title={`${snapshot.git.shortSha} ${snapshot.git.lastSubject}`}
          >
            <GitBranch className="h-3.5 w-3.5 text-emerald-400" />
            <span className="font-mono font-medium">{snapshot.git.branch || "HEAD"}</span>
            {snapshot.git.shortSha && (
              <span className="font-mono text-[11px] text-zinc-500">
                {snapshot.git.shortSha}
              </span>
            )}
            {snapshot.git.dirtyCount > 0 && (
              <span className="rounded bg-zinc-800 px-1 text-[10px] font-medium text-amber-300">
                {snapshot.git.dirtyCount} 变更
              </span>
            )}
          </div>
        )}

        {snapshot?.svn.available && (snapshot.svn.conflicts?.length ?? 0) > 0 && (
          <button
            onClick={onToggleSvnConflicts}
            className="flex items-center gap-1.5 rounded-md bg-rose-500/20 px-2.5 py-1 text-xs font-medium text-rose-200 ring-1 ring-rose-500/45 transition hover:bg-rose-500/30"
            title={`检测到 ${snapshot.svn.conflicts.length} 个 SVN 冲突，点击展开/收起详情：\n${snapshot.svn.conflicts.map((c) => c.path).join("\n")}`}
          >
            <AlertTriangle className="h-3.5 w-3.5 text-rose-400" />
            <span>SVN 冲突 ({snapshot.svn.conflicts.length})</span>
          </button>
        )}

        {snapshot?.svn.available && (
          <div
            className="hidden items-center gap-1.5 rounded-md bg-zinc-900 px-2.5 py-1 text-xs text-zinc-300 ring-1 ring-zinc-800 2xl:flex"
            title={`${snapshot.svn.url}\n最后提交: ${snapshot.svn.lastAuthor} (${snapshot.svn.lastDate})`}
          >
            <Database className="h-3.5 w-3.5 text-sky-400" />
            <span className="font-mono font-medium">r{snapshot.svn.revision}</span>
            {snapshot.svn.lastAuthor && (
              <span className="text-[11px] text-zinc-500">{snapshot.svn.lastAuthor}</span>
            )}
          </div>
        )}

        <div className="mx-1 h-4 w-px bg-zinc-800" />

        <button
          onClick={onRefresh}
          disabled={refreshing}
          title="刷新 Git / SVN / 进程状态"
          className="flex h-8 w-8 items-center justify-center rounded-md text-zinc-400 transition hover:bg-zinc-800/80 hover:text-zinc-100 disabled:opacity-50"
        >
          <RefreshCw className={`h-4 w-4 ${refreshing ? "animate-spin" : ""}`} />
        </button>

        {snapshot?.projectRoot && (
          <button
            onClick={() => onOpenFolder(snapshot.projectRoot)}
            title={`打开目录 ${snapshot.projectRoot}`}
            className="flex h-8 w-8 items-center justify-center rounded-md text-zinc-400 transition hover:bg-zinc-800/80 hover:text-zinc-100"
          >
            <FolderOpen className="h-4 w-4" />
          </button>
        )}

        <button
          onClick={onOpenSettings}
          title="工作区与外观设置"
          className="flex h-8 items-center gap-1.5 rounded-md bg-zinc-900 px-2.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 hover:text-white"
        >
          <Settings className="h-3.5 w-3.5" />
          <span className="hidden sm:inline">设置</span>
        </button>

        {inTauri && (
          <div className="ml-1 flex h-13 items-stretch border-l border-zinc-800/80">
            <button
              type="button"
              onClick={() => void getCurrentWindow().minimize().catch(() => {})}
              title="最小化"
              aria-label="最小化"
              className="flex w-11 items-center justify-center text-zinc-400 transition hover:bg-zinc-800/90 hover:text-zinc-100"
            >
              <Minus className="h-3.5 w-3.5" />
            </button>
            <button
              type="button"
              onClick={() =>
                void getCurrentWindow().toggleMaximize().catch(() => {})
              }
              title={isMaximized ? "向下还原" : "最大化"}
              aria-label={isMaximized ? "向下还原" : "最大化"}
              className="flex w-11 items-center justify-center text-zinc-400 transition hover:bg-zinc-800/90 hover:text-zinc-100"
            >
              {isMaximized ? (
                <svg
                  className="h-3 w-3"
                  viewBox="0 0 12 12"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.2"
                  aria-hidden="true"
                >
                  <path d="M3.5 3.5V1.5H10.5V8.5H8.5" />
                  <rect x="1.5" y="3.5" width="7" height="7" rx="0.6" />
                </svg>
              ) : (
                <svg
                  className="h-3 w-3"
                  viewBox="0 0 12 12"
                  fill="none"
                  stroke="currentColor"
                  strokeWidth="1.2"
                  aria-hidden="true"
                >
                  <rect x="1.75" y="1.75" width="8.5" height="8.5" rx="0.75" />
                </svg>
              )}
            </button>
            <button
              type="button"
              onClick={() => void getCurrentWindow().close().catch(() => {})}
              title="关闭"
              aria-label="关闭"
              className="flex w-11 items-center justify-center text-zinc-400 transition hover:bg-rose-600 hover:text-white"
            >
              <X className="h-4 w-4" />
            </button>
          </div>
        )}
      </div>
    </header>
  );
}
