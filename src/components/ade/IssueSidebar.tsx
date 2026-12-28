import { useEffect, useMemo, useState } from "react";
import { useDraggable, useDroppable } from "@dnd-kit/core";
import {
  Archive,
  ArchiveRestore,
  ChevronDown,
  ChevronRight,
  Clock,
  Columns3,
  Filter,
  LayoutList,
  Loader2,
  PanelLeft,
  PanelLeftClose,
  PanelLeftOpen,
  Play,
  Plus,
  Search,
  Sparkles,
  Square,
  X,
} from "lucide-react";
import type {
  AgentProfile,
  AgentRun,
  Issue,
  IssuePriority,
  IssueStatus,
  WorkspaceEntry,
} from "../../types";
import type { BoardColumnSpec } from "./BoardColumn";
import {
  BUILT_IN_STATUS_ORDER,
  PRIORITY_META,
  PRIORITY_ORDER,
  STATUS_META,
  formatCountdownMs,
  formatRelativeTime,
  labelChipStyle,
} from "./config";
import { AgentAvatar, HumanAvatar, PriorityIcon, StatusIcon } from "./Glyphs";
import { getWorkspaceColorMeta } from "../workspaceMeta";

export type BoardViewMode = "board" | "list" | "issue";
export type BoardGroupByMode = "status" | "project" | "assignee" | "priority";

const SIDEBAR_WIDTH_KEY = "megacook.issueSidebarWidth";
const DEFAULT_SIDEBAR_WIDTH = 304;
const MIN_SIDEBAR_WIDTH = 244;
const MAX_SIDEBAR_WIDTH = 440;

function loadInitialSidebarWidth(): number {
  try {
    const raw = window.localStorage.getItem(SIDEBAR_WIDTH_KEY);
    if (raw) {
      const n = Number(raw);
      if (Number.isFinite(n) && n >= MIN_SIDEBAR_WIDTH && n <= MAX_SIDEBAR_WIDTH) {
        return n;
      }
    }
  } catch {
    // ignore
  }
  return DEFAULT_SIDEBAR_WIDTH;
}

interface SidebarIssueRowProps {
  issue: Issue;
  workspace?: WorkspaceEntry;
  showWorkspaceBadge?: boolean;
  agentMap: Map<string, AgentProfile>;
  activeRun?: AgentRun;
  runCount: number;
  selected: boolean;
  nowTick: number;
  draggable?: boolean;
  onSelect: () => void;
  onDispatch: () => void;
  onCancelRun: (runId: string) => void;
  onRestoreArchived?: () => void;
}

export function SidebarIssueRowContent({
  issue,
  workspace,
  showWorkspaceBadge = true,
  agentMap,
  activeRun,
  runCount,
  selected,
  nowTick,
  onSelect,
  onDispatch,
  onCancelRun,
  onRestoreArchived,
}: Omit<SidebarIssueRowProps, "draggable">) {
  const agent =
    issue.assigneeType === "agent" && issue.assigneeId
      ? agentMap.get(issue.assigneeId)
      : undefined;
  const isWaitingQuota = activeRun?.status === "waiting_quota";
  const isWorking = Boolean(activeRun && !isWaitingQuota);
  const wsColor = workspace ? getWorkspaceColorMeta(workspace.color) : null;

  return (
    <div
      data-issue-card="true"
      onClick={onSelect}
      className={`group relative cursor-pointer border-l-2 px-2.5 py-2 transition ${
        selected
          ? "border-l-sky-400 bg-sky-500/12"
          : isWaitingQuota
            ? "border-l-amber-500/60 bg-amber-500/[0.04] hover:bg-zinc-900/80"
            : isWorking
              ? "border-l-sky-500/50 bg-sky-500/[0.04] hover:bg-zinc-900/80"
              : "border-l-transparent hover:bg-zinc-900/75"
      }`}
    >
      {/* Top Row: Priority + Identifier + Workspace + Live Badge / Quick Action */}
      <div className="flex items-center justify-between gap-1.5">
        <div className="flex min-w-0 items-center gap-1.5">
          <PriorityIcon priority={issue.priority} className="h-3 w-3 shrink-0" />
          <span className="truncate font-mono text-[10.5px] font-medium text-zinc-400">
            {issue.identifier}
          </span>
          {showWorkspaceBadge && workspace && wsColor && (
            <span
              className={`inline-flex max-w-[78px] items-center gap-1 truncate rounded px-1 py-0.2 text-[9px] font-medium ring-1 ${wsColor.pill}`}
              title={`项目: ${workspace.name}`}
            >
              <span className={`h-1 w-1 shrink-0 rounded-full ${wsColor.dot}`} />
              <span className="truncate">{workspace.name}</span>
            </span>
          )}
          {runCount > 0 && (
            <span className="rounded bg-zinc-800/80 px-1 py-0.2 font-mono text-[9px] text-zinc-500">
              {runCount}
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {onRestoreArchived ? (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onRestoreArchived();
              }}
              title="恢复到看板"
              className="inline-flex items-center gap-0.5 rounded bg-zinc-800 px-1.5 py-0.5 text-[10px] font-medium text-zinc-300 opacity-0 transition group-hover:opacity-100 hover:bg-sky-500/20 hover:text-sky-200"
            >
              <ArchiveRestore className="h-2.5 w-2.5" />
              恢复
            </button>
          ) : isWaitingQuota && activeRun ? (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onCancelRun(activeRun.runId);
              }}
              title="点击取消额度冷却等待"
              className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-amber-300 ring-1 ring-amber-500/35 hover:bg-rose-500/20 hover:text-rose-200"
            >
              <Clock className="h-2.5 w-2.5" />
              {activeRun.quotaWait
                ? formatCountdownMs(activeRun.quotaWait.resumeAtMs, nowTick)
                : "冷却"}
            </button>
          ) : isWorking && activeRun ? (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onCancelRun(activeRun.runId);
              }}
              title="点击停止 Agent 运行"
              className="inline-flex items-center gap-1 rounded bg-sky-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-sky-300 ring-1 ring-sky-500/35 hover:bg-rose-500/20 hover:text-rose-200"
            >
              <Loader2 className="h-2.5 w-2.5 animate-spin group-hover:hidden" />
              <Square className="hidden h-2.5 w-2.5 fill-current group-hover:inline" />
              <span className="group-hover:hidden">运行中</span>
              <span className="hidden group-hover:inline">停止</span>
            </button>
          ) : (
            <button
              type="button"
              onClick={(e) => {
                e.stopPropagation();
                onDispatch();
              }}
              title={
                agent
                  ? `立即派发给 ${agent.name}`
                  : "使用默认 Agent 执行"
              }
              className="inline-flex items-center gap-0.5 rounded bg-zinc-800/90 px-1.5 py-0.5 text-[9.5px] font-medium text-zinc-300 opacity-0 ring-1 ring-zinc-700/80 transition group-hover:opacity-100 hover:bg-sky-500/20 hover:text-sky-200 hover:ring-sky-500/40"
            >
              <Play className="h-2.5 w-2.5 fill-current" />
              执行
            </button>
          )}
        </div>
      </div>

      {/* Title */}
      <div
        className={`mt-1 line-clamp-2 text-xs leading-snug font-medium ${
          selected ? "text-zinc-50" : "text-zinc-200"
        }`}
      >
        {issue.title}
      </div>

      {/* Compact Footer: Assignee + First Label + Time */}
      <div className="mt-1.5 flex items-center justify-between gap-1.5 text-[10px] text-zinc-500">
        <div className="flex min-w-0 items-center gap-1.5">
          {agent ? (
            <span className="inline-flex min-w-0 items-center gap-1 text-zinc-400">
              <AgentAvatar agent={agent} size="xs" working={isWorking} />
              <span className="truncate">{agent.name}</span>
            </span>
          ) : issue.assigneeType === "human" ? (
            <span className="inline-flex items-center gap-1 text-zinc-400">
              <HumanAvatar size="xs" />
              <span>Developer</span>
            </span>
          ) : (
            <span className="text-zinc-600">未指派</span>
          )}
          {issue.labels[0] && (
            <span
              className={`hidden max-w-[76px] truncate rounded px-1 py-0.2 text-[9.5px] sm:inline-block ${labelChipStyle(issue.labels[0])}`}
            >
              {issue.labels[0]}
            </span>
          )}
        </div>

        <span className="shrink-0 text-[9.5px] text-zinc-600">
          {formatRelativeTime(issue.updatedAtMs)}
        </span>
      </div>
    </div>
  );
}

function DraggableSidebarIssueRow(props: SidebarIssueRowProps) {
  const { attributes, listeners, setNodeRef, isDragging } = useDraggable({
    id: props.issue.id,
    disabled: props.draggable === false,
  });

  return (
    <div
      ref={setNodeRef}
      {...listeners}
      {...attributes}
      className={isDragging ? "opacity-35" : ""}
    >
      <SidebarIssueRowContent {...props} />
    </div>
  );
}

interface SidebarGroupSectionProps {
  column: BoardColumnSpec;
  issues: Issue[];
  workspaceMap?: Map<string, WorkspaceEntry>;
  showWorkspaceBadge?: boolean;
  agentMap: Map<string, AgentProfile>;
  activeRunsByIssue: Map<string, AgentRun>;
  runCountByIssue: Map<string, number>;
  selectedIssueId: string | null;
  collapsed: boolean;
  nowTick: number;
  onToggleCollapse: () => void;
  onSelectIssue: (id: string) => void;
  onCreateInColumn: (col: BoardColumnSpec) => void;
  onArchiveColumn?: (status: IssueStatus) => void;
  onDispatchIssue: (issue: Issue) => void;
  onCancelRun: (runId: string) => void;
}

function SidebarGroupSection({
  column,
  issues,
  workspaceMap,
  showWorkspaceBadge,
  agentMap,
  activeRunsByIssue,
  runCountByIssue,
  selectedIssueId,
  collapsed,
  nowTick,
  onToggleCollapse,
  onSelectIssue,
  onCreateInColumn,
  onArchiveColumn,
  onDispatchIssue,
  onCancelRun,
}: SidebarGroupSectionProps) {
  const { setNodeRef, isOver } = useDroppable({ id: column.id });
  const assigneeAgent =
    column.assigneeType === "agent" && column.assigneeId
      ? agentMap.get(column.assigneeId)
      : undefined;
  const canArchive =
    (column.status === "done" || column.status === "cancelled") &&
    issues.length > 0 &&
    Boolean(onArchiveColumn);

  return (
    <section
      ref={setNodeRef}
      className={`border-b border-zinc-800/70 transition-colors ${
        isOver ? "bg-sky-500/[0.08] ring-1 ring-inset ring-sky-500/45" : ""
      }`}
    >
      {/* Section Header */}
      <div className="group/sec flex items-center justify-between gap-1 bg-zinc-950/90 px-2 py-1.5">
        <button
          type="button"
          onClick={onToggleCollapse}
          className="flex min-w-0 flex-1 items-center gap-1.5 text-left"
        >
          {collapsed ? (
            <ChevronRight className="h-3 w-3 shrink-0 text-zinc-500" />
          ) : (
            <ChevronDown className="h-3 w-3 shrink-0 text-zinc-500" />
          )}
          {column.status && (
            <StatusIcon status={column.status} className="h-3.5 w-3.5 shrink-0" />
          )}
          {column.priority && (
            <PriorityIcon
              priority={column.priority}
              className="h-3.5 w-3.5 shrink-0"
            />
          )}
          {column.workspace && (
            <span
              className={`h-2 w-2 shrink-0 rounded-full ${getWorkspaceColorMeta(column.workspace.color).dot}`}
            />
          )}
          {assigneeAgent && <AgentAvatar agent={assigneeAgent} size="xs" />}
          {column.assigneeType === "human" && <HumanAvatar size="xs" />}
          <span className="truncate text-[11px] font-semibold text-zinc-200">
            {column.title}
          </span>
          {column.subtitle && (
            <span className="hidden truncate text-[10px] text-zinc-500 sm:inline">
              {column.subtitle}
            </span>
          )}
          <span className="rounded bg-zinc-900 px-1.5 py-0.2 font-mono text-[10px] text-zinc-400 ring-1 ring-zinc-800">
            {issues.length}
          </span>
        </button>

        <div className="flex shrink-0 items-center gap-0.5">
          {canArchive && column.status && (
            <button
              type="button"
              onClick={() => onArchiveColumn?.(column.status!)}
              title={`归档「${column.title}」全部 ${issues.length} 条`}
              className="rounded p-1 text-zinc-500 opacity-0 transition group-hover/sec:opacity-100 hover:bg-zinc-800 hover:text-amber-300"
            >
              <Archive className="h-3 w-3" />
            </button>
          )}
          <button
            type="button"
            onClick={() => onCreateInColumn(column)}
            title={`在「${column.title}」新建 Issue`}
            className="rounded p-1 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-100"
          >
            <Plus className="h-3 w-3" />
          </button>
        </div>
      </div>

      {/* Section Items */}
      {!collapsed && (
        <div className="divide-y divide-zinc-800/45">
          {issues.length === 0 ? (
            <div className="px-3 py-2 text-center text-[10.5px] text-zinc-600">
              {isOver ? "松开移入此分组" : "空"}
            </div>
          ) : (
            issues.map((issue) => (
              <DraggableSidebarIssueRow
                key={issue.id}
                issue={issue}
                workspace={
                  issue.workspaceId
                    ? workspaceMap?.get(issue.workspaceId)
                    : undefined
                }
                showWorkspaceBadge={showWorkspaceBadge}
                agentMap={agentMap}
                activeRun={activeRunsByIssue.get(issue.id)}
                runCount={runCountByIssue.get(issue.id) ?? 0}
                selected={selectedIssueId === issue.id}
                nowTick={nowTick}
                onSelect={() => onSelectIssue(issue.id)}
                onDispatch={() => onDispatchIssue(issue)}
                onCancelRun={onCancelRun}
              />
            ))
          )}
        </div>
      )}
    </section>
  );
}

interface IssueSidebarProps {
  viewMode: BoardViewMode;
  onChangeViewMode: (mode: BoardViewMode) => void;
  columns: BoardColumnSpec[];
  issuesByColumn: Map<string, Issue[]>;
  archivedIssues: Issue[];
  archivedCount: number;
  showArchived: boolean;
  onToggleArchived: () => void;
  totalFilteredCount: number;
  search: string;
  onChangeSearch: (v: string) => void;
  searchPlaceholder: string;
  groupBy: BoardGroupByMode;
  onChangeGroupBy: (g: BoardGroupByMode) => void;
  priorityFilter: IssuePriority | "all";
  onChangePriorityFilter: (p: IssuePriority | "all") => void;
  assigneeFilter: string;
  onChangeAssigneeFilter: (a: string) => void;
  visibleStatuses: IssueStatus[];
  onToggleStatusColumn: (status: IssueStatus) => void;
  autoDispatchOnMove: boolean;
  onChangeAutoDispatchOnMove: (v: boolean) => void;
  workspaces?: WorkspaceEntry[];
  workspaceFilter?: string;
  onChangeWorkspaceFilter?: (wsId: string) => void;
  agents: AgentProfile[];
  agentMap: Map<string, AgentProfile>;
  activeRunsByIssue: Map<string, AgentRun>;
  runCountByIssue: Map<string, number>;
  selectedIssueId: string | null;
  nowTick: number;
  onSelectIssue: (id: string) => void;
  onCreateIssue: (col?: BoardColumnSpec) => void;
  onArchiveColumn: (status: IssueStatus) => void;
  onRestoreArchived: (issueId: string) => void;
  onDispatchIssue: (issue: Issue) => void;
  onCancelRun: (runId: string) => void;
}

export function IssueSidebar({
  viewMode,
  onChangeViewMode,
  columns,
  issuesByColumn,
  archivedIssues,
  archivedCount,
  showArchived,
  onToggleArchived,
  totalFilteredCount,
  search,
  onChangeSearch,
  searchPlaceholder,
  groupBy,
  onChangeGroupBy,
  priorityFilter,
  onChangePriorityFilter,
  assigneeFilter,
  onChangeAssigneeFilter,
  visibleStatuses,
  onToggleStatusColumn,
  autoDispatchOnMove,
  onChangeAutoDispatchOnMove,
  workspaces,
  workspaceFilter,
  onChangeWorkspaceFilter,
  agents,
  agentMap,
  activeRunsByIssue,
  runCountByIssue,
  selectedIssueId,
  nowTick,
  onSelectIssue,
  onCreateIssue,
  onArchiveColumn,
  onRestoreArchived,
  onDispatchIssue,
  onCancelRun,
}: IssueSidebarProps) {
  const [sidebarWidth, setSidebarWidth] = useState<number>(
    loadInitialSidebarWidth,
  );
  const [resizing, setResizing] = useState(false);
  const [collapsedRail, setCollapsedRail] = useState(false);
  const [filterMenuOpen, setFilterMenuOpen] = useState(false);
  const [collapsedGroups, setCollapsedGroups] = useState<Record<string, boolean>>(
    {},
  );

  useEffect(() => {
    try {
      window.localStorage.setItem(
        SIDEBAR_WIDTH_KEY,
        String(Math.round(sidebarWidth)),
      );
    } catch {
      // ignore
    }
  }, [sidebarWidth]);

  useEffect(() => {
    if (!resizing) return;
    const onMove = (e: MouseEvent) => {
      // Account for left SpaceRail (~64px)
      const railOffset = 64;
      const next = Math.max(
        MIN_SIDEBAR_WIDTH,
        Math.min(MAX_SIDEBAR_WIDTH, e.clientX - railOffset),
      );
      setSidebarWidth(next);
    };
    const onUp = () => setResizing(false);
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [resizing]);

  const workspaceMap = useMemo(
    () => new Map((workspaces ?? []).map((w) => [w.id, w])),
    [workspaces],
  );
  const showWorkspaceBadge =
    (workspaces?.length ?? 0) > 1 &&
    (workspaceFilter ?? "all") === "all" &&
    groupBy !== "project";

  const hasActiveFilter =
    priorityFilter !== "all" ||
    assigneeFilter !== "all" ||
    (workspaceFilter ?? "all") !== "all" ||
    groupBy !== "status" ||
    showArchived;

  const activeRunsList = Array.from(activeRunsByIssue.values());

  if (collapsedRail) {
    return (
      <aside className="flex w-11 shrink-0 flex-col items-center gap-2 border-r border-zinc-800/90 bg-zinc-950 py-2.5">
        <button
          type="button"
          onClick={() => setCollapsedRail(false)}
          title="展开左侧看板边栏"
          className="flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100"
        >
          <PanelLeftOpen className="h-4 w-4" />
        </button>
        <button
          type="button"
          onClick={() => onChangeViewMode("board")}
          title="切换回完整看板视图"
          className="flex h-7 w-7 items-center justify-center rounded-md text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-100"
        >
          <Columns3 className="h-3.5 w-3.5" />
        </button>
        <button
          type="button"
          onClick={() => onCreateIssue()}
          title="新建 Issue (C)"
          className="flex h-7 w-7 items-center justify-center rounded-md bg-sky-500/20 text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/30"
        >
          <Plus className="h-3.5 w-3.5" />
        </button>

        {activeRunsList.length > 0 && (
          <div className="mt-2 flex flex-col items-center gap-1.5 border-t border-zinc-800/80 pt-2">
            {activeRunsList.slice(0, 6).map((run) => (
              <button
                key={run.runId}
                type="button"
                onClick={() => onSelectIssue(run.issueId)}
                title={`${run.issueIdentifier} · ${run.agentName} 运行中`}
                className={`flex h-7 w-7 items-center justify-center rounded-md ring-1 transition ${
                  selectedIssueId === run.issueId
                    ? "bg-sky-500/25 text-sky-200 ring-sky-500/50"
                    : "bg-zinc-900 text-sky-400 ring-zinc-800 hover:bg-zinc-800"
                }`}
              >
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
              </button>
            ))}
          </div>
        )}
      </aside>
    );
  }

  return (
    <aside
      style={{ width: `${sidebarWidth}px` }}
      className="relative flex h-full shrink-0 flex-col border-r border-zinc-800/90 bg-zinc-950"
    >
      {/* Top Bar: View Switcher + New Issue + Collapse */}
      <div className="flex items-center justify-between gap-1.5 border-b border-zinc-800/80 px-2.5 py-2">
        <div className="flex items-center rounded-lg bg-zinc-900 p-0.5 ring-1 ring-zinc-800">
          <button
            type="button"
            onClick={() => onChangeViewMode("board")}
            title="看板视图"
            className={`flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] transition ${
              viewMode === "board"
                ? "bg-zinc-800 text-zinc-100"
                : "text-zinc-500 hover:text-zinc-200"
            }`}
          >
            <Columns3 className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={() => onChangeViewMode("list")}
            title="列表视图"
            className={`flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] transition ${
              viewMode === "list"
                ? "bg-zinc-800 text-zinc-100"
                : "text-zinc-500 hover:text-zinc-200"
            }`}
          >
            <LayoutList className="h-3.5 w-3.5" />
          </button>
          <button
            type="button"
            onClick={() => onChangeViewMode("issue")}
            title="Issue 专注视图（左侧窄边栏操作看板）"
            className={`flex items-center gap-1 rounded-md px-1.5 py-1 text-[11px] font-medium transition ${
              viewMode === "issue"
                ? "bg-sky-500/20 text-sky-300"
                : "text-zinc-500 hover:text-zinc-200"
            }`}
          >
            <PanelLeft className="h-3.5 w-3.5" />
            <span>Issue</span>
          </button>
        </div>

        <div className="flex items-center gap-1">
          <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400 ring-1 ring-zinc-800">
            {totalFilteredCount}
          </span>
          <button
            type="button"
            onClick={() => onCreateIssue()}
            title="新建 Issue (快捷键 C)"
            className="flex h-7 items-center gap-1 rounded-md bg-sky-500 px-2 text-[11px] font-semibold text-zinc-950 transition hover:bg-sky-400"
          >
            <Plus className="h-3.5 w-3.5" />
            <span>新建</span>
          </button>
          <button
            type="button"
            onClick={() => setCollapsedRail(true)}
            title="收起左侧边栏"
            className="flex h-7 w-7 items-center justify-center rounded-md text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
          >
            <PanelLeftClose className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Search + Compact Filter Popover */}
      <div className="relative flex items-center gap-1.5 border-b border-zinc-800/80 px-2.5 py-2">
        <div className="relative min-w-0 flex-1">
          <Search className="pointer-events-none absolute top-1/2 left-2 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
          <input
            type="text"
            value={search}
            onChange={(e) => onChangeSearch(e.target.value)}
            placeholder={searchPlaceholder}
            className="w-full rounded-lg border border-zinc-800 bg-zinc-900/90 py-1 pr-6 pl-7 text-xs text-zinc-200 placeholder-zinc-500 outline-none focus:border-sky-500/60"
          />
          {search && (
            <button
              type="button"
              onClick={() => onChangeSearch("")}
              className="absolute top-1/2 right-1.5 -translate-y-1/2 text-zinc-500 hover:text-zinc-200"
            >
              <X className="h-3 w-3" />
            </button>
          )}
        </div>

        <button
          type="button"
          onClick={() => setFilterMenuOpen((v) => !v)}
          title="分组与筛选"
          className={`relative flex h-7 w-7 shrink-0 items-center justify-center rounded-lg border transition ${
            filterMenuOpen || hasActiveFilter
              ? "border-sky-500/50 bg-sky-500/15 text-sky-300"
              : "border-zinc-800 bg-zinc-900 text-zinc-400 hover:text-zinc-200"
          }`}
        >
          <Filter className="h-3.5 w-3.5" />
          {hasActiveFilter && (
            <span className="absolute -top-0.5 -right-0.5 h-2 w-2 rounded-full bg-sky-400" />
          )}
        </button>

        {filterMenuOpen && (
          <div className="absolute top-full right-2 left-2 z-40 mt-1 space-y-3 rounded-xl border border-zinc-800 bg-zinc-950 p-3 shadow-2xl">
            <div className="flex items-center justify-between">
              <span className="text-[11px] font-semibold text-zinc-300">
                边栏看板筛选与分组
              </span>
              <button
                type="button"
                onClick={() => setFilterMenuOpen(false)}
                className="rounded p-0.5 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
              >
                <X className="h-3.5 w-3.5" />
              </button>
            </div>

            {/* Workspace Filter */}
            {workspaces && workspaces.length > 1 && onChangeWorkspaceFilter && (
              <div className="space-y-1">
                <label className="text-[10.5px] text-zinc-500">项目筛选</label>
                <select
                  value={workspaceFilter ?? "all"}
                  onChange={(e) => onChangeWorkspaceFilter(e.target.value)}
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
                >
                  <option value="all">全部项目</option>
                  {workspaces.map((w) => (
                    <option key={w.id} value={w.id}>
                      {w.name}
                    </option>
                  ))}
                </select>
              </div>
            )}

            {/* Group By */}
            {!showArchived && (
              <div className="space-y-1">
                <label className="text-[10.5px] text-zinc-500">分组方式</label>
                <select
                  value={groupBy}
                  onChange={(e) =>
                    onChangeGroupBy(e.target.value as BoardGroupByMode)
                  }
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
                >
                  <option value="status">按状态分组</option>
                  <option value="project">按项目分组</option>
                  <option value="assignee">按 Agent / 负责人</option>
                  <option value="priority">按优先级分组</option>
                </select>
              </div>
            )}

            {/* Priority + Assignee */}
            <div className="grid grid-cols-2 gap-2">
              <div className="space-y-1">
                <label className="text-[10.5px] text-zinc-500">优先级</label>
                <select
                  value={priorityFilter}
                  onChange={(e) =>
                    onChangePriorityFilter(
                      e.target.value as IssuePriority | "all",
                    )
                  }
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-xs text-zinc-200 outline-none focus:border-sky-500"
                >
                  <option value="all">全部</option>
                  {PRIORITY_ORDER.map((p) => (
                    <option key={p} value={p}>
                      {PRIORITY_META[p].zhLabel}
                    </option>
                  ))}
                </select>
              </div>
              <div className="space-y-1">
                <label className="text-[10.5px] text-zinc-500">负责人</label>
                <select
                  value={assigneeFilter}
                  onChange={(e) => onChangeAssigneeFilter(e.target.value)}
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-xs text-zinc-200 outline-none focus:border-sky-500"
                >
                  <option value="all">全部</option>
                  <option value="unassigned">未指派</option>
                  <option value="human:developer">Developer</option>
                  {agents.map((a) => (
                    <option key={a.id} value={`agent:${a.id}`}>
                      {a.name}
                    </option>
                  ))}
                </select>
              </div>
            </div>

            {/* Visible Statuses */}
            {!showArchived && groupBy === "status" && (
              <div className="space-y-1">
                <span className="text-[10.5px] text-zinc-500">显示状态分组</span>
                <div className="flex flex-wrap gap-1">
                  {BUILT_IN_STATUS_ORDER.map((s) => {
                    const active = visibleStatuses.includes(s);
                    return (
                      <button
                        key={s}
                        type="button"
                        onClick={() => onToggleStatusColumn(s)}
                        className={`rounded-md px-2 py-0.5 text-[10.5px] transition ${
                          active
                            ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-500/40"
                            : "bg-zinc-900 text-zinc-500 ring-1 ring-zinc-800 hover:text-zinc-300"
                        }`}
                      >
                        {STATUS_META[s].label}
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            {/* Auto-dispatch + Archived */}
            <div className="space-y-1.5 border-t border-zinc-800/80 pt-2">
              <label className="flex cursor-pointer items-center justify-between gap-2 text-xs text-zinc-300">
                <span className="flex items-center gap-1.5">
                  <Sparkles className="h-3.5 w-3.5 text-sky-400" />
                  拖拽变更分组自动派发
                </span>
                <input
                  type="checkbox"
                  checked={autoDispatchOnMove}
                  onChange={(e) => onChangeAutoDispatchOnMove(e.target.checked)}
                  className="h-3.5 w-3.5 accent-sky-500"
                />
              </label>

              {(archivedCount > 0 || showArchived) && (
                <button
                  type="button"
                  onClick={() => {
                    onToggleArchived();
                    setFilterMenuOpen(false);
                  }}
                  className={`flex w-full items-center justify-between rounded-lg px-2.5 py-1.5 text-xs font-medium ring-1 transition ${
                    showArchived
                      ? "bg-amber-500/15 text-amber-200 ring-amber-500/40"
                      : "bg-zinc-900 text-zinc-300 ring-zinc-800 hover:bg-zinc-800"
                  }`}
                >
                  <span className="flex items-center gap-1.5">
                    <Archive className="h-3.5 w-3.5" />
                    {showArchived ? "返回活跃任务" : "查看已归档任务"}
                  </span>
                  <span className="font-mono text-[10px]">{archivedCount}</span>
                </button>
              )}
            </div>
          </div>
        )}
      </div>

      {/* Active Archived Banner */}
      {showArchived && (
        <div className="flex items-center justify-between border-b border-amber-500/25 bg-amber-500/10 px-2.5 py-1.5 text-[11px] text-amber-200">
          <span className="flex items-center gap-1">
            <Archive className="h-3 w-3" />
            已归档 ({archivedIssues.length})
          </span>
          <button
            type="button"
            onClick={onToggleArchived}
            className="text-[10.5px] text-amber-300 underline hover:text-amber-100"
          >
            返回活跃
          </button>
        </div>
      )}

      {/* Scrollable Grouped Mini-Board */}
      <div className="min-h-0 flex-1 overflow-y-auto">
        {showArchived ? (
          archivedIssues.length === 0 ? (
            <div className="px-4 py-10 text-center text-xs text-zinc-500">
              暂无已归档任务
            </div>
          ) : (
            <div className="divide-y divide-zinc-800/50">
              {archivedIssues.map((issue) => (
                <SidebarIssueRowContent
                  key={issue.id}
                  issue={issue}
                  workspace={
                    issue.workspaceId
                      ? workspaceMap.get(issue.workspaceId)
                      : undefined
                  }
                  showWorkspaceBadge={showWorkspaceBadge}
                  agentMap={agentMap}
                  activeRun={activeRunsByIssue.get(issue.id)}
                  runCount={runCountByIssue.get(issue.id) ?? 0}
                  selected={selectedIssueId === issue.id}
                  nowTick={nowTick}
                  onSelect={() => onSelectIssue(issue.id)}
                  onDispatch={() => onDispatchIssue(issue)}
                  onCancelRun={onCancelRun}
                  onRestoreArchived={() => onRestoreArchived(issue.id)}
                />
              ))}
            </div>
          )
        ) : (
          columns.map((col) => (
            <SidebarGroupSection
              key={col.id}
              column={col}
              issues={issuesByColumn.get(col.id) ?? []}
              workspaceMap={workspaceMap}
              showWorkspaceBadge={showWorkspaceBadge}
              agentMap={agentMap}
              activeRunsByIssue={activeRunsByIssue}
              runCountByIssue={runCountByIssue}
              selectedIssueId={selectedIssueId}
              collapsed={Boolean(collapsedGroups[col.id])}
              nowTick={nowTick}
              onToggleCollapse={() =>
                setCollapsedGroups((prev) => ({
                  ...prev,
                  [col.id]: !prev[col.id],
                }))
              }
              onSelectIssue={onSelectIssue}
              onCreateInColumn={(c) => onCreateIssue(c)}
              onArchiveColumn={onArchiveColumn}
              onDispatchIssue={onDispatchIssue}
              onCancelRun={onCancelRun}
            />
          ))
        )}
      </div>

      {/* Right Edge Drag-to-Resize Handle */}
      <div
        onMouseDown={(e) => {
          e.preventDefault();
          setResizing(true);
        }}
        title="拖拽调节左侧边栏宽度"
        className={`absolute inset-y-0 -right-1 z-20 w-2 cursor-col-resize transition ${
          resizing ? "bg-sky-500/45" : "hover:bg-sky-500/25"
        }`}
      />
    </aside>
  );
}
