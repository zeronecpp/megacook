import { useEffect, useMemo, useState } from "react";
import {
  AlertTriangle,
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Cloud,
  Database,
  FileJson,
  FolderGit2,
  FolderOpen,
  FolderSearch,
  GitBranch,
  KanbanSquare,
  Loader2,
  Pencil,
  Pin,
  Plus,
  RefreshCw,
  Search,
  Server,
  Trash2,
  Wifi,
  X,
  XCircle,
} from "lucide-react";
import { adeApi } from "../api/ade";
import { workbenchApi } from "../api/tauri";
import type {
  AdeSnapshot,
  CodexCloudEnvironment,
  Issue,
  SaveWorkspaceRequest,
  SshConfigHost,
  SshTestResult,
  WorkspaceEntry,
  WorkspaceKind,
  WorkspaceSnapshot,
  WorkspaceTarget,
} from "../types";
import { PriorityIcon, StatusIcon } from "./ade/Glyphs";
import { STATUS_META } from "./ade/config";
import {
  WORKSPACE_COLOR_OPTIONS,
  formatWorkspaceTargetSummary,
  getWorkspaceColorMeta,
  workspaceKindLabel,
} from "./workspaceMeta";

interface ProjectsViewProps {
  workspaces: WorkspaceEntry[];
  snapshots: WorkspaceSnapshot[];
  activeWorkspaceId: string;
  ade: AdeSnapshot;
  refreshing: boolean;
  onRefresh: () => void;
  onSaveWorkspace: (req: SaveWorkspaceRequest) => Promise<void>;
  onDeleteWorkspace: (workspaceId: string) => Promise<void>;
  onOpenBoardForWorkspace: (workspaceId: string) => void;
  onCreateIssueForWorkspace: (workspaceId: string) => void;
  onOpenIssue: (issueId: string) => void;
  onOpenFolder: (path: string) => void;
  onActivateLocalWorkspace: (workspaceId: string) => Promise<void>;
}

export function ProjectsView({
  workspaces,
  snapshots,
  activeWorkspaceId,
  ade,
  refreshing,
  onRefresh,
  onSaveWorkspace,
  onDeleteWorkspace,
  onOpenBoardForWorkspace,
  onCreateIssueForWorkspace,
  onOpenIssue,
  onOpenFolder,
  onActivateLocalWorkspace,
}: ProjectsViewProps) {
  const [kindFilter, setKindFilter] = useState<WorkspaceKind | "all">("all");
  const [search, setSearch] = useState("");
  const [expandedIds, setExpandedIds] = useState<Record<string, boolean>>({});
  const [modalState, setModalState] = useState<
    | { mode: "create"; initialKind?: WorkspaceKind }
    | { mode: "edit"; workspace: WorkspaceEntry }
    | null
  >(null);
  const [deletingId, setDeletingId] = useState<string | null>(null);

  const snapshotMap = useMemo(() => {
    const map = new Map<string, WorkspaceSnapshot>();
    for (const s of snapshots) {
      map.set(s.workspaceId, s);
    }
    return map;
  }, [snapshots]);

  const activeRunsByWorkspace = useMemo(() => {
    const map = new Map<string, number>();
    for (const r of ade.runs) {
      if (r.status === "running" || r.status === "waiting_quota") {
        const key = r.workspaceId || activeWorkspaceId;
        map.set(key, (map.get(key) ?? 0) + 1);
      }
    }
    return map;
  }, [ade.runs, activeWorkspaceId]);

  const issuesByWorkspace = useMemo(() => {
    const map = new Map<string, Issue[]>();
    for (const issue of ade.issues) {
      if (issue.archived) continue;
      const key = issue.workspaceId || activeWorkspaceId;
      const list = map.get(key);
      if (list) list.push(issue);
      else map.set(key, [issue]);
    }
    for (const list of map.values()) {
      list.sort((a, b) => b.updatedAtMs - a.updatedAtMs);
    }
    return map;
  }, [ade.issues, activeWorkspaceId]);

  const filteredWorkspaces = useMemo(() => {
    const q = search.trim().toLowerCase();
    return [...workspaces]
      .filter((w) => {
        if (kindFilter !== "all" && w.target.kind !== kindFilter) return false;
        if (!q) return true;
        const summary = formatWorkspaceTargetSummary(w.target).toLowerCase();
        return w.name.toLowerCase().includes(q) || summary.includes(q);
      })
      .sort((a, b) => {
        if (a.pinned !== b.pinned) return a.pinned ? -1 : 1;
        return b.lastUsedAtMs - a.lastUsedAtMs;
      });
  }, [workspaces, kindFilter, search]);

  const totals = useMemo(() => {
    let activeIssues = 0;
    let runningAgents = 0;
    for (const i of ade.issues) {
      if (!i.archived && i.status !== "done" && i.status !== "cancelled") {
        activeIssues++;
      }
    }
    for (const r of ade.runs) {
      if (r.status === "running" || r.status === "waiting_quota") {
        runningAgents++;
      }
    }
    return {
      totalProjects: workspaces.length,
      localCount: workspaces.filter((w) => w.target.kind === "local").length,
      sshCount: workspaces.filter((w) => w.target.kind === "ssh").length,
      cloudCount: workspaces.filter((w) => w.target.kind === "codex_cloud").length,
      activeIssues,
      runningAgents,
    };
  }, [workspaces, ade.issues, ade.runs]);

  const toggleExpand = (id: string) => {
    setExpandedIds((prev) => ({ ...prev, [id]: !prev[id] }));
  };

  const handleTogglePin = async (ws: WorkspaceEntry) => {
    await onSaveWorkspace({
      id: ws.id,
      name: ws.name,
      color: ws.color,
      pinned: !ws.pinned,
      target: ws.target,
    });
  };

  const handleDelete = async (ws: WorkspaceEntry) => {
    if (workspaces.length <= 1) return;
    setDeletingId(ws.id);
    try {
      await onDeleteWorkspace(ws.id);
    } finally {
      setDeletingId(null);
    }
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden bg-zinc-950">
      {/* Header Toolbar */}
      <div className="shrink-0 border-b border-zinc-800/80 bg-zinc-950/90 px-6 py-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <div className="flex items-center gap-2.5">
              <h2 className="text-base font-semibold tracking-tight text-zinc-100">
                项目与工作空间
              </h2>
              <span className="rounded-md bg-zinc-900 px-2 py-0.5 font-mono text-[11px] text-zinc-400 ring-1 ring-zinc-800">
                {totals.totalProjects} 个项目
              </span>
              <span className="rounded-md bg-zinc-900 px-2 py-0.5 font-mono text-[11px] text-zinc-400 ring-1 ring-zinc-800">
                {totals.activeIssues} 个进行中工单
              </span>
              {totals.runningAgents > 0 && (
                <span className="inline-flex items-center gap-1.5 rounded-md bg-sky-500/15 px-2 py-0.5 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35">
                  <span className="h-1.5 w-1.5 animate-ping rounded-full bg-sky-400" />
                  {totals.runningAgents} 个 Agent 运行中
                </span>
              )}
            </div>
            <p className="mt-1 text-xs text-zinc-500">
              统一管理本地目录、SSH 远程目录与 Codex Cloud 云端环境。通用本机 Agent 自动适用于所有本地项目；每个工单严格隔离在其所属项目中执行。
            </p>
          </div>

          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onRefresh}
              disabled={refreshing}
              className="flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-50"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`}
              />
              刷新状态
            </button>
            <button
              type="button"
              onClick={() => setModalState({ mode: "create", initialKind: "local" })}
              className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-3.5 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
            >
              <Plus className="h-3.5 w-3.5" />
              添加项目
            </button>
          </div>
        </div>

        {/* Filters */}
        <div className="mt-3.5 flex flex-wrap items-center justify-between gap-2.5">
          <div className="inline-flex items-center gap-1 rounded-xl border border-zinc-800 bg-zinc-900/60 p-1">
            {(
              [
                { id: "all", label: `全部 (${totals.totalProjects})` },
                { id: "local", label: `本地目录 (${totals.localCount})` },
                { id: "ssh", label: `SSH 远程 (${totals.sshCount})` },
                { id: "codex_cloud", label: `Codex Cloud (${totals.cloudCount})` },
              ] as const
            ).map((tab) => {
              const active = kindFilter === tab.id;
              return (
                <button
                  key={tab.id}
                  type="button"
                  onClick={() => setKindFilter(tab.id)}
                  className={`rounded-lg px-2.5 py-1 text-xs font-medium transition ${
                    active
                      ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {tab.label}
                </button>
              );
            })}
          </div>

          <div className="relative w-64">
            <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
            <input
              type="text"
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              placeholder="搜索项目名、路径或主机..."
              className="w-full rounded-lg border border-zinc-800 bg-zinc-900/80 py-1.5 pr-7 pl-8 text-xs text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-500"
            />
            {search && (
              <button
                type="button"
                onClick={() => setSearch("")}
                className="absolute top-1/2 right-2 -translate-y-1/2 text-zinc-500 hover:text-zinc-200"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            )}
          </div>
        </div>
      </div>

      {/* Project Cards List */}
      <div className="min-h-0 flex-1 overflow-y-auto p-6">
        {filteredWorkspaces.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-zinc-800 bg-zinc-900/30 py-16 text-center">
            <FolderGit2 className="h-8 w-8 text-zinc-600" />
            <p className="mt-3 text-sm font-medium text-zinc-300">
              暂无匹配的项目工作空间
            </p>
            <p className="mt-1 text-xs text-zinc-500">
              点击右上角「添加项目」即可接入本地代码目录、SSH 远程目录或 Codex Cloud 环境。
            </p>
          </div>
        ) : (
          <div className="grid grid-cols-1 gap-4 xl:grid-cols-2">
            {filteredWorkspaces.map((ws) => {
              const snap = snapshotMap.get(ws.id);
              const colorMeta = getWorkspaceColorMeta(ws.color);
              const issues = issuesByWorkspace.get(ws.id) ?? [];
              const runningCount = activeRunsByWorkspace.get(ws.id) ?? 0;
              const isExpanded = Boolean(expandedIds[ws.id]);
              const isActiveLocal = ws.id === activeWorkspaceId;

              const todoCount = issues.filter(
                (i) => i.status === "backlog" || i.status === "todo",
              ).length;
              const progressCount = issues.filter(
                (i) => i.status === "in_progress" || i.status === "blocked",
              ).length;
              const reviewCount = issues.filter(
                (i) => i.status === "in_review",
              ).length;
              const doneCount = issues.filter((i) => i.status === "done").length;

              const KindIcon =
                ws.target.kind === "local"
                  ? FolderGit2
                  : ws.target.kind === "ssh"
                    ? Server
                    : Cloud;

              return (
                <div
                  key={ws.id}
                  className={`flex flex-col rounded-2xl border bg-zinc-900/55 transition ${
                    runningCount > 0
                      ? "border-sky-500/40 shadow-[0_0_0_1px_rgba(56,189,248,0.12)]"
                      : "border-zinc-800/90 hover:border-zinc-700/90"
                  }`}
                >
                  {/* Card Top */}
                  <div className="p-4">
                    <div className="flex items-start justify-between gap-3">
                      <div className="flex min-w-0 items-start gap-3">
                        <div
                          className={`mt-0.5 flex h-9 w-9 shrink-0 items-center justify-center rounded-xl ring-1 ${colorMeta.pill}`}
                        >
                          <KindIcon className="h-4.5 w-4.5" />
                        </div>
                        <div className="min-w-0">
                          <div className="flex flex-wrap items-center gap-2">
                            <span
                              className={`h-2 w-2 shrink-0 rounded-full ${colorMeta.dot}`}
                            />
                            <h3 className="truncate text-sm font-semibold text-zinc-100">
                              {ws.name}
                            </h3>
                            <span className="rounded bg-zinc-800/90 px-1.5 py-0.5 text-[10px] font-medium text-zinc-400">
                              {workspaceKindLabel(ws.target.kind)}
                            </span>
                            {ws.target.kind === "local" && isActiveLocal && (
                              <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-medium text-sky-300 ring-1 ring-sky-500/30">
                                工程台默认
                              </span>
                            )}
                            {runningCount > 0 && (
                              <span className="inline-flex items-center gap-1 rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-medium text-sky-300 ring-1 ring-sky-500/35">
                                <Loader2 className="h-2.5 w-2.5 animate-spin" />
                                {runningCount} 运行中
                              </span>
                            )}
                          </div>
                          <p
                            className="mt-1 truncate font-mono text-[11px] text-zinc-500"
                            title={formatWorkspaceTargetSummary(ws.target)}
                          >
                            {formatWorkspaceTargetSummary(ws.target)}
                          </p>
                        </div>
                      </div>

                      {/* Top-right Quick Icon Actions */}
                      <div className="flex shrink-0 items-center gap-1">
                        <button
                          type="button"
                          onClick={() => void handleTogglePin(ws)}
                          title={ws.pinned ? "取消置顶" : "置顶项目"}
                          className={`rounded-lg p-1.5 transition ${
                            ws.pinned
                              ? "bg-amber-500/15 text-amber-300 hover:bg-amber-500/25"
                              : "text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
                          }`}
                        >
                          <Pin className="h-3.5 w-3.5" />
                        </button>
                        {ws.target.kind === "local" && ws.target.rootPath && (
                          <button
                            type="button"
                            onClick={() =>
                              ws.target.kind === "local" &&
                              onOpenFolder(ws.target.rootPath)
                            }
                            title="在资源管理器中打开目录"
                            className="rounded-lg p-1.5 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
                          >
                            <FolderOpen className="h-3.5 w-3.5" />
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => setModalState({ mode: "edit", workspace: ws })}
                          title="编辑项目配置"
                          className="rounded-lg p-1.5 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
                        >
                          <Pencil className="h-3.5 w-3.5" />
                        </button>
                        {workspaces.length > 1 && (
                          <button
                            type="button"
                            disabled={deletingId === ws.id}
                            onClick={() => void handleDelete(ws)}
                            title="移除该项目（保留已有工单历史）"
                            className="rounded-lg p-1.5 text-zinc-500 transition hover:bg-rose-500/15 hover:text-rose-300 disabled:opacity-40"
                          >
                            <Trash2 className="h-3.5 w-3.5" />
                          </button>
                        )}
                      </div>
                    </div>

                    {/* Local VCS & Engine Pills */}
                    {ws.target.kind === "local" && snap && (
                      <div className="mt-3 flex flex-wrap items-center gap-1.5 text-[11px]">
                        {snap.git.available && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-zinc-950/80 px-2 py-0.5 text-zinc-300 ring-1 ring-zinc-800">
                            <GitBranch className="h-3 w-3 text-emerald-400" />
                            <span className="font-mono">
                              {snap.git.branch || "HEAD"}
                            </span>
                            {snap.git.dirtyCount > 0 && (
                              <span className="text-amber-300">
                                · {snap.git.dirtyCount} 变更
                              </span>
                            )}
                          </span>
                        )}
                        {snap.svn.available && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-zinc-950/80 px-2 py-0.5 text-zinc-300 ring-1 ring-zinc-800">
                            <Database className="h-3 w-3 text-sky-400" />
                            <span className="font-mono">r{snap.svn.revision}</span>
                          </span>
                        )}
                        {snap.svn.conflicts.length > 0 && (
                          <span className="inline-flex items-center gap-1 rounded-md bg-rose-500/15 px-2 py-0.5 font-medium text-rose-300 ring-1 ring-rose-500/35">
                            <AlertTriangle className="h-3 w-3" />
                            SVN 冲突 ({snap.svn.conflicts.length})
                          </span>
                        )}
                        {snap.health.hasUproject && (
                          <span
                            className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 ring-1 ${
                              snap.health.hasUnrealEditor && snap.health.hasUbt
                                ? "bg-violet-500/10 text-violet-300 ring-violet-500/30"
                                : "bg-amber-500/10 text-amber-300 ring-amber-500/30"
                            }`}
                          >
                            {snap.uprojectName}
                            {snap.health.hasUnrealEditor ? " · UE就绪" : " · 引擎待配置"}
                          </span>
                        )}
                        {snap.projectConfigSource && (
                          <span className="rounded-md bg-zinc-950/80 px-2 py-0.5 font-mono text-[10px] text-zinc-500 ring-1 ring-zinc-800">
                            {snap.projectConfig.issuePrefix}
                          </span>
                        )}
                      </div>
                    )}

                    {/* Issue Summary + Primary Action Bar */}
                    <div className="mt-3.5 flex flex-wrap items-center justify-between gap-2 border-t border-zinc-800/70 pt-3">
                      <div className="flex flex-wrap items-center gap-2 text-[11px] text-zinc-400">
                        <button
                          type="button"
                          onClick={() => toggleExpand(ws.id)}
                          className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 font-medium text-zinc-300 transition hover:bg-zinc-800"
                        >
                          {isExpanded ? (
                            <ChevronDown className="h-3.5 w-3.5" />
                          ) : (
                            <ChevronRight className="h-3.5 w-3.5" />
                          )}
                          <span>{issues.length} 个工单</span>
                        </button>
                        <span className="text-zinc-600">·</span>
                        <span>待办 {todoCount}</span>
                        <span className="text-sky-400/90">进行 {progressCount}</span>
                        <span className="text-violet-400/90">审阅 {reviewCount}</span>
                        <span className="text-emerald-400/80">完成 {doneCount}</span>
                      </div>

                      <div className="flex items-center gap-1.5">
                        {ws.target.kind === "local" && !isActiveLocal && (
                          <button
                            type="button"
                            onClick={() => void onActivateLocalWorkspace(ws.id)}
                            className="rounded-lg bg-zinc-800/80 px-2.5 py-1 text-[11px] font-medium text-zinc-300 transition hover:bg-zinc-700 hover:text-zinc-100"
                            title="设为顶部栏和工程台当前本地项目"
                          >
                            设为工程台
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => onCreateIssueForWorkspace(ws.id)}
                          className="inline-flex items-center gap-1 rounded-lg bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200 transition hover:bg-zinc-700"
                        >
                          <Plus className="h-3 w-3" />
                          新建工单
                        </button>
                        <button
                          type="button"
                          onClick={() => onOpenBoardForWorkspace(ws.id)}
                          className="inline-flex items-center gap-1 rounded-lg bg-sky-500/15 px-2.5 py-1 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25"
                        >
                          <KanbanSquare className="h-3 w-3" />
                          进入看板
                        </button>
                      </div>
                    </div>
                  </div>

                  {/* Expandable Issue List inside Project Card */}
                  {isExpanded && (
                    <div className="border-t border-zinc-800/80 bg-zinc-950/60 px-4 py-2.5">
                      {issues.length === 0 ? (
                        <p className="py-2 text-center text-xs text-zinc-500">
                          该项目下暂无活跃工单
                        </p>
                      ) : (
                        <div className="max-h-64 space-y-1 overflow-y-auto">
                          {issues.map((issue) => (
                            <button
                              key={issue.id}
                              type="button"
                              onClick={() => onOpenIssue(issue.id)}
                              className="flex w-full items-center justify-between gap-2 rounded-lg px-2 py-1.5 text-left text-xs transition hover:bg-zinc-900"
                            >
                              <div className="flex min-w-0 items-center gap-2">
                                <StatusIcon status={issue.status} />
                                <PriorityIcon priority={issue.priority} />
                                <span className="shrink-0 font-mono text-[11px] text-zinc-500">
                                  {issue.identifier}
                                </span>
                                <span className="truncate text-zinc-200">
                                  {issue.title}
                                </span>
                              </div>
                              <span className="shrink-0 rounded bg-zinc-900 px-1.5 py-0.5 text-[10px] text-zinc-400 ring-1 ring-zinc-800">
                                {STATUS_META[issue.status].label}
                              </span>
                            </button>
                          ))}
                        </div>
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        )}
      </div>

      {modalState && (
        <WorkspaceEditorModal
          mode={modalState.mode}
          initialKind={
            modalState.mode === "edit"
              ? modalState.workspace.target.kind
              : modalState.initialKind ?? "local"
          }
          existing={modalState.mode === "edit" ? modalState.workspace : undefined}
          existingWorkspaces={workspaces}
          onClose={() => setModalState(null)}
          onSave={async (req) => {
            await onSaveWorkspace(req);
            setModalState(null);
          }}
        />
      )}
    </div>
  );
}

interface WorkspaceEditorModalProps {
  mode: "create" | "edit";
  initialKind: WorkspaceKind;
  existing?: WorkspaceEntry;
  existingWorkspaces: WorkspaceEntry[];
  onClose: () => void;
  onSave: (req: SaveWorkspaceRequest) => Promise<void>;
}

function WorkspaceEditorModal({
  mode,
  initialKind,
  existing,
  existingWorkspaces,
  onClose,
  onSave,
}: WorkspaceEditorModalProps) {
  const [kind, setKind] = useState<WorkspaceKind>(initialKind);
  const [name, setName] = useState(existing?.name ?? "");
  const [color, setColor] = useState(existing?.color ?? "");
  const [pinned, setPinned] = useState(existing?.pinned ?? false);

  // Local fields
  const [rootPath, setRootPath] = useState(
    existing?.target.kind === "local" ? existing.target.rootPath : "",
  );
  const [ueOverride, setUeOverride] = useState(
    existing?.target.kind === "local" ? (existing.target.ueRootOverride ?? "") : "",
  );
  const [configPath, setConfigPath] = useState(
    existing?.target.kind === "local"
      ? (existing.target.projectConfigPath ?? "")
      : "",
  );
  const [showAdvancedLocal, setShowAdvancedLocal] = useState(
    Boolean(
      existing?.target.kind === "local" &&
        (existing.target.ueRootOverride || existing.target.projectConfigPath),
    ),
  );

  // SSH fields
  const [sshHost, setSshHost] = useState(
    existing?.target.kind === "ssh" ? existing.target.host : "",
  );
  const [sshUser, setSshUser] = useState(
    existing?.target.kind === "ssh" ? existing.target.user : "",
  );
  const [sshPort, setSshPort] = useState(
    existing?.target.kind === "ssh" && existing.target.port
      ? String(existing.target.port)
      : "",
  );
  const [sshIdentity, setSshIdentity] = useState(
    existing?.target.kind === "ssh" ? existing.target.identityFile : "",
  );
  const [sshRemoteCwd, setSshRemoteCwd] = useState(
    existing?.target.kind === "ssh" ? existing.target.remoteCwd : "",
  );
  const [sshHosts, setSshHosts] = useState<SshConfigHost[]>([]);
  const [testingSsh, setTestingSsh] = useState(false);
  const [sshTestResult, setSshTestResult] = useState<SshTestResult | null>(null);

  // Codex Cloud fields
  const [cloudEnvId, setCloudEnvId] = useState(
    existing?.target.kind === "codex_cloud" ? existing.target.envId : "",
  );
  const [cloudLabel, setCloudLabel] = useState(
    existing?.target.kind === "codex_cloud" ? existing.target.label : "",
  );
  const [cloudEnvs, setCloudEnvs] = useState<CodexCloudEnvironment[]>([]);
  const [loadingCloudEnvs, setLoadingCloudEnvs] = useState(false);

  const [saving, setSaving] = useState(false);
  const [error, setError] = useState<string | null>(null);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

  useEffect(() => {
    if (kind === "ssh") {
      void adeApi.listSshConfigHosts().then(setSshHosts).catch(() => {});
    } else if (kind === "codex_cloud") {
      setLoadingCloudEnvs(true);
      void adeApi
        .listCodexCloudEnvironments()
        .then(setCloudEnvs)
        .catch(() => {})
        .finally(() => setLoadingCloudEnvs(false));
    }
  }, [kind]);

  const existingCloudIds = useMemo(() => {
    const set = new Set<string>();
    for (const w of existingWorkspaces) {
      if (w.id === existing?.id) continue;
      if (w.target.kind === "codex_cloud") {
        set.add(w.target.envId || "default");
      }
    }
    return set;
  }, [existingWorkspaces, existing?.id]);

  const handleTestSsh = async () => {
    if (!sshHost.trim()) return;
    setTestingSsh(true);
    setSshTestResult(null);
    try {
      const res = await adeApi.testSshAgent({
        provider: "codex",
        ssh: {
          enabled: true,
          host: sshHost.trim(),
          user: sshUser.trim(),
          port: sshPort.trim() ? Number(sshPort.trim()) || null : null,
          identityFile: sshIdentity.trim(),
          remoteCwd: sshRemoteCwd.trim(),
        },
      });
      setSshTestResult(res);
    } catch (err) {
      setSshTestResult({
        ok: false,
        latencyMs: 0,
        remoteInfo: "",
        remoteCliPath: null,
        remoteCwdExists: false,
        remoteHasGit: false,
        message: String(err),
      });
    } finally {
      setTestingSsh(false);
    }
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);

    let target: WorkspaceTarget;
    if (kind === "local") {
      if (!rootPath.trim()) {
        setError("请选择或输入本地项目根目录");
        return;
      }
      target = {
        kind: "local",
        rootPath: rootPath.trim(),
        ueRootOverride: ueOverride.trim() || null,
        projectConfigPath: configPath.trim() || null,
      };
    } else if (kind === "ssh") {
      if (!sshHost.trim()) {
        setError("请输入 SSH 主机名或 ~/.ssh/config 别名");
        return;
      }
      target = {
        kind: "ssh",
        host: sshHost.trim(),
        user: sshUser.trim(),
        port: sshPort.trim() ? Number(sshPort.trim()) || null : null,
        identityFile: sshIdentity.trim(),
        remoteCwd: sshRemoteCwd.trim(),
      };
    } else {
      target = {
        kind: "codex_cloud",
        envId: cloudEnvId.trim(),
        label: cloudLabel.trim() || name.trim(),
      };
    }

    setSaving(true);
    try {
      await onSave({
        id: existing?.id ?? null,
        name: name.trim() || null,
        color: color || null,
        pinned,
        target,
        activate: mode === "create" && kind === "local",
      });
    } catch (err) {
      setError(String(err));
    } finally {
      setSaving(false);
    }
  };

  return (
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="flex max-h-[88vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-950 shadow-2xl">
        {/* Header */}
        <div className="shrink-0 border-b border-zinc-800/90 px-5 pt-4 pb-3">
          <div className="flex items-start justify-between gap-3">
            <div>
              <h3 className="text-sm font-semibold text-zinc-100">
                {mode === "create" ? "添加项目 / 工作空间" : "编辑项目配置"}
              </h3>
              <p className="mt-0.5 text-xs text-zinc-500">
                支持本地代码目录、SSH 远程目录与 Codex Cloud 云端环境
              </p>
            </div>
            <button
              type="button"
              onClick={onClose}
              className="rounded-md p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div className="mt-3 grid grid-cols-3 gap-1.5 rounded-xl border border-zinc-800 bg-zinc-900/70 p-1">
            {(
              [
                { id: "local", label: "本地目录", icon: FolderGit2 },
                { id: "ssh", label: "SSH 远程", icon: Server },
                { id: "codex_cloud", label: "Codex Cloud", icon: Cloud },
              ] as const
            ).map(({ id, label, icon: Icon }) => {
              const active = kind === id;
              return (
                <button
                  key={id}
                  type="button"
                  onClick={() => setKind(id)}
                  className={`flex items-center justify-center gap-1.5 rounded-lg py-1.5 text-xs font-medium transition ${
                    active
                      ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  <Icon className="h-3.5 w-3.5" />
                  {label}
                </button>
              );
            })}
          </div>
        </div>

        <form onSubmit={handleSubmit} className="flex min-h-0 flex-1 flex-col">
          <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
            {/* Local Target Form */}
            {kind === "local" && (
              <>
                <div className="space-y-1.5">
                  <label className="text-xs font-medium text-zinc-300">
                    本地项目根目录
                  </label>
                  <div className="flex gap-2">
                    <input
                      type="text"
                      value={rootPath}
                      onChange={(e) => setRootPath(e.target.value)}
                      placeholder="例如 D:\Projects\MyApp"
                      className="flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                    <button
                      type="button"
                      onClick={async () => {
                        const picked = await workbenchApi.pickDirectory(
                          "选择项目根目录",
                          rootPath || undefined,
                        );
                        if (picked) setRootPath(picked);
                      }}
                      className="flex items-center gap-1.5 rounded-lg bg-zinc-800 px-3 text-xs text-zinc-200 hover:bg-zinc-700"
                    >
                      <FolderSearch className="h-3.5 w-3.5" />
                      浏览
                    </button>
                  </div>
                  <p className="text-[11px] text-zinc-500">
                    自动探测 `.megacook.json`、`*.uproject`、UE 引擎关联及 Git/SVN 状态，所有通用本机 Agent 立即可用。
                  </p>
                </div>

                <div>
                  <button
                    type="button"
                    onClick={() => setShowAdvancedLocal((v) => !v)}
                    className="inline-flex items-center gap-1 text-xs text-zinc-400 hover:text-zinc-200"
                  >
                    {showAdvancedLocal ? (
                      <ChevronDown className="h-3.5 w-3.5" />
                    ) : (
                      <ChevronRight className="h-3.5 w-3.5" />
                    )}
                    高级配置（可选：UE 引擎覆盖 / 自定义配置 JSON）
                  </button>

                  {showAdvancedLocal && (
                    <div className="mt-2.5 space-y-3 rounded-xl border border-zinc-800/80 bg-zinc-900/40 p-3">
                      <div className="space-y-1.5">
                        <label className="text-[11px] font-medium text-zinc-400">
                          UnrealEngine 根目录覆盖
                        </label>
                        <div className="flex gap-2">
                          <input
                            type="text"
                            value={ueOverride}
                            onChange={(e) => setUeOverride(e.target.value)}
                            placeholder="留空自动检测"
                            className="flex-1 rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                          />
                          <button
                            type="button"
                            onClick={async () => {
                              const picked = await workbenchApi.pickDirectory(
                                "选择 UnrealEngine 根目录",
                                ueOverride || undefined,
                              );
                              if (picked) setUeOverride(picked);
                            }}
                            className="rounded-lg bg-zinc-800 px-2.5 text-xs text-zinc-200 hover:bg-zinc-700"
                          >
                            浏览
                          </button>
                        </div>
                      </div>
                      <div className="space-y-1.5">
                        <label className="text-[11px] font-medium text-zinc-400">
                          项目配置文件 (.json)
                        </label>
                        <div className="flex gap-2">
                          <input
                            type="text"
                            value={configPath}
                            onChange={(e) => setConfigPath(e.target.value)}
                            placeholder="留空自动加载 <项目根目录>/.megacook.json"
                            className="flex-1 rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                          />
                          <button
                            type="button"
                            onClick={async () => {
                              const picked = await workbenchApi.pickFile(
                                "选择项目配置文件 (.json)",
                                configPath || rootPath || undefined,
                                [{ name: "JSON Config", extensions: ["json"] }],
                              );
                              if (picked) setConfigPath(picked);
                            }}
                            className="flex items-center gap-1 rounded-lg bg-zinc-800 px-2.5 text-xs text-zinc-200 hover:bg-zinc-700"
                          >
                            <FileJson className="h-3.5 w-3.5" />
                            选择
                          </button>
                        </div>
                      </div>
                    </div>
                  )}
                </div>
              </>
            )}

            {/* SSH Target Form */}
            {kind === "ssh" && (
              <div className="space-y-3">
                {sshHosts.length > 0 && (
                  <div className="space-y-1.5">
                    <span className="text-[11px] text-zinc-400">
                      快速填入 ~/.ssh/config 主机:
                    </span>
                    <div className="flex flex-wrap gap-1.5">
                      {sshHosts.map((h) => (
                        <button
                          key={h.alias}
                          type="button"
                          onClick={() => {
                            setSshHost(h.alias);
                            setSshUser("");
                            setSshPort("");
                            setSshIdentity("");
                          }}
                          className="rounded-md bg-zinc-900 px-2 py-1 font-mono text-[11px] text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 hover:text-sky-300"
                        >
                          {h.alias}
                        </button>
                      ))}
                    </div>
                  </div>
                )}

                <div className="grid grid-cols-3 gap-2">
                  <div className="col-span-2 space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      SSH 主机 / Alias
                    </label>
                    <input
                      type="text"
                      value={sshHost}
                      onChange={(e) => setSshHost(e.target.value)}
                      placeholder="例如 dev-linux 或 10.0.0.12"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                  <div className="space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      端口（可选）
                    </label>
                    <input
                      type="text"
                      value={sshPort}
                      onChange={(e) => setSshPort(e.target.value)}
                      placeholder="22"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div className="space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      用户名（可选）
                    </label>
                    <input
                      type="text"
                      value={sshUser}
                      onChange={(e) => setSshUser(e.target.value)}
                      placeholder="留空走 ~/.ssh/config"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                  <div className="space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      私钥路径（可选）
                    </label>
                    <input
                      type="text"
                      value={sshIdentity}
                      onChange={(e) => setSshIdentity(e.target.value)}
                      placeholder="留空走 ssh-agent"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                </div>

                <div className="space-y-1">
                  <label className="text-xs font-medium text-zinc-300">
                    远程工作目录 (remoteCwd)
                  </label>
                  <div className="flex gap-2">
                    <input
                      type="text"
                      value={sshRemoteCwd}
                      onChange={(e) => setSshRemoteCwd(e.target.value)}
                      placeholder="例如 /data/workspace/my-server"
                      className="flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                    <button
                      type="button"
                      disabled={testingSsh || !sshHost.trim()}
                      onClick={() => void handleTestSsh()}
                      className="flex items-center gap-1.5 rounded-lg bg-zinc-800 px-3 text-xs text-zinc-200 transition hover:bg-zinc-700 disabled:opacity-40"
                    >
                      {testingSsh ? (
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                      ) : (
                        <Wifi className="h-3.5 w-3.5" />
                      )}
                      测试连接
                    </button>
                  </div>
                </div>

                {sshTestResult && (
                  <div
                    className={`flex items-start gap-2 rounded-lg border px-3 py-2 text-xs ${
                      sshTestResult.ok
                        ? "border-emerald-500/35 bg-emerald-500/10 text-emerald-200"
                        : "border-rose-500/35 bg-rose-500/10 text-rose-200"
                    }`}
                  >
                    {sshTestResult.ok ? (
                      <CheckCircle2 className="mt-0.5 h-3.5 w-3.5 shrink-0 text-emerald-400" />
                    ) : (
                      <XCircle className="mt-0.5 h-3.5 w-3.5 shrink-0 text-rose-400" />
                    )}
                    <span className="break-all">{sshTestResult.message}</span>
                  </div>
                )}
              </div>
            )}

            {/* Codex Cloud Target Form */}
            {kind === "codex_cloud" && (
              <div className="space-y-3">
                <div className="space-y-1.5">
                  <div className="flex items-center justify-between">
                    <label className="text-xs font-medium text-zinc-300">
                      自动发现的 Codex Cloud 环境
                    </label>
                    {loadingCloudEnvs && (
                      <span className="inline-flex items-center gap-1 text-[11px] text-zinc-500">
                        <Loader2 className="h-3 w-3 animate-spin" />
                        扫描本地 Codex 缓存...
                      </span>
                    )}
                  </div>
                  {cloudEnvs.length > 0 ? (
                    <div className="grid max-h-48 grid-cols-1 gap-1.5 overflow-y-auto pr-1">
                      {cloudEnvs.map((env) => {
                        const effectiveId = env.isDefault ? "" : env.id;
                        const selected =
                          cloudEnvId.trim() === effectiveId &&
                          (cloudLabel.trim() === env.name ||
                            (!cloudLabel.trim() && env.isDefault));
                        const alreadyAdded = existingCloudIds.has(
                          effectiveId || "default",
                        );
                        return (
                          <button
                            key={env.id}
                            type="button"
                            onClick={() => {
                              setCloudEnvId(effectiveId);
                              setCloudLabel(env.name);
                              if (!name.trim()) setName(env.name);
                            }}
                            className={`flex items-center justify-between gap-2 rounded-xl border px-3 py-2 text-left transition ${
                              selected
                                ? "border-sky-500/60 bg-sky-500/12"
                                : "border-zinc-800 bg-zinc-900/60 hover:border-zinc-700"
                            }`}
                          >
                            <div className="min-w-0">
                              <div className="flex items-center gap-2">
                                <Cloud className="h-3.5 w-3.5 shrink-0 text-sky-400" />
                                <span className="truncate text-xs font-medium text-zinc-100">
                                  {env.name}
                                </span>
                                {env.isDefault && (
                                  <span className="rounded bg-zinc-800 px-1.5 py-0.5 text-[10px] text-zinc-400">
                                    默认
                                  </span>
                                )}
                                {alreadyAdded && (
                                  <span className="rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300">
                                    已添加
                                  </span>
                                )}
                              </div>
                              {env.repositories.length > 0 && (
                                <p className="mt-0.5 truncate font-mono text-[10.5px] text-zinc-500">
                                  {env.repositories.join(", ")}
                                </p>
                              )}
                            </div>
                            {selected && (
                              <Check className="h-4 w-4 shrink-0 text-sky-400" />
                            )}
                          </button>
                        );
                      })}
                    </div>
                  ) : (
                    !loadingCloudEnvs && (
                      <p className="rounded-lg border border-zinc-800 bg-zinc-900/50 px-3 py-2 text-xs text-zinc-500">
                        未在本地 Codex App 缓存中发现云端环境，可直接下方手动输入 Environment ID（留空则使用默认云环境）。
                      </p>
                    )
                  )}
                </div>

                <div className="grid grid-cols-2 gap-2">
                  <div className="space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      环境标签
                    </label>
                    <input
                      type="text"
                      value={cloudLabel}
                      onChange={(e) => setCloudLabel(e.target.value)}
                      placeholder="例如 SoulRogue"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                  <div className="space-y-1">
                    <label className="text-xs font-medium text-zinc-300">
                      Environment ID（可选）
                    </label>
                    <input
                      type="text"
                      value={cloudEnvId}
                      onChange={(e) => setCloudEnvId(e.target.value)}
                      placeholder="留空走默认云环境"
                      className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                    />
                  </div>
                </div>

                <div className="flex items-center gap-2 rounded-lg border border-sky-500/20 bg-sky-500/8 px-3 py-2 text-[11px] text-sky-200/90">
                  <Bot className="h-3.5 w-3.5 shrink-0 text-sky-400" />
                  <span>
                    Codex Cloud 工作空间的工单会自动限定仅可指派 Codex 类型的 Agent 角色，防止误派发本机 Agent。
                  </span>
                </div>
              </div>
            )}

            {/* Common Display Name & Color */}
            <div className="grid grid-cols-1 gap-3 border-t border-zinc-800/80 pt-3 sm:grid-cols-2">
              <div className="space-y-1">
                <label className="text-xs font-medium text-zinc-300">
                  显示名称（可选）
                </label>
                <input
                  type="text"
                  value={name}
                  onChange={(e) => setName(e.target.value)}
                  placeholder="留空自动从目录或环境名推导"
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 text-xs text-zinc-100 outline-none focus:border-sky-500"
                />
              </div>

              <div className="space-y-1">
                <label className="text-xs font-medium text-zinc-300">
                  标识颜色
                </label>
                <div className="flex flex-wrap items-center gap-1.5 py-1">
                  {WORKSPACE_COLOR_OPTIONS.map((opt) => {
                    const active = color === opt.id;
                    return (
                      <button
                        key={opt.id}
                        type="button"
                        onClick={() => setColor(opt.id)}
                        title={opt.label}
                        className={`flex h-6 w-6 items-center justify-center rounded-full border transition ${
                          active
                            ? "border-white scale-110"
                            : "border-transparent opacity-75 hover:opacity-100"
                        }`}
                      >
                        <span className={`h-4 w-4 rounded-full ${opt.dot}`} />
                      </button>
                    );
                  })}
                </div>
              </div>
            </div>

            <label className="flex cursor-pointer items-center gap-2 text-xs text-zinc-300">
              <input
                type="checkbox"
                checked={pinned}
                onChange={(e) => setPinned(e.target.checked)}
                className="rounded border-zinc-700 bg-zinc-900 accent-sky-500"
              />
              置顶该项目（排在项目视图和看板筛选栏前排）
            </label>

            {error && (
              <div className="rounded-lg border border-rose-500/35 bg-rose-500/10 px-3 py-2 text-xs text-rose-200">
                {error}
              </div>
            )}
          </div>

          <div className="flex shrink-0 justify-end gap-2 border-t border-zinc-800/90 px-5 py-3.5">
            <button
              type="button"
              onClick={onClose}
              className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
            >
              取消
            </button>
            <button
              type="submit"
              disabled={saving}
              className="rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400 disabled:opacity-50"
            >
              {saving ? "保存中..." : mode === "create" ? "添加项目" : "保存修改"}
            </button>
          </div>
        </form>
      </div>
    </div>
  );
}
