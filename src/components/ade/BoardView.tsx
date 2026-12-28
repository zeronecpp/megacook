import { useCallback, useEffect, useMemo, useState } from "react";
import {
  DndContext,
  DragOverlay,
  PointerSensor,
  closestCorners,
  useSensor,
  useSensors,
  type DragEndEvent,
  type DragStartEvent,
} from "@dnd-kit/core";
import {
  Archive,
  ArchiveRestore,
  Clock,
  Cloud,
  Columns3,
  FolderGit2,
  LayoutList,
  Loader2,
  PanelLeft,
  Plus,
  Search,
  Server,
  SlidersHorizontal,
  Sparkles,
  X,
} from "lucide-react";
import type {
  AddCommentRequest,
  AdeSnapshot,
  AgentRun,
  CreateIssueRequest,
  Issue,
  IssuePriority,
  IssueStatus,
  ProjectConfig,
  UpdateIssueRequest,
  WorkspaceEntry,
} from "../../types";
import { getWorkspaceColorMeta, workspaceKindLabel } from "../workspaceMeta";
import {
  BUILT_IN_STATUS_ORDER,
  DEFAULT_VISIBLE_STATUSES,
  PRIORITY_META,
  PRIORITY_ORDER,
  STATUS_META,
  formatCountdownMs,
  formatRelativeTime,
  labelChipStyle,
} from "./config";
import {
  BoardCardContent,
  DEFAULT_CARD_DISPLAY,
  type CardDisplayPrefs,
} from "./BoardCard";
import { BoardColumn, type BoardColumnSpec } from "./BoardColumn";
import { CreateIssueModal } from "./CreateIssueModal";
import { AgentAvatar, HumanAvatar, PriorityIcon, StatusIcon } from "./Glyphs";
import { IssuePeek } from "./IssuePeek";
import {
  IssueSidebar,
  SidebarIssueRowContent,
  type BoardGroupByMode,
  type BoardViewMode,
} from "./IssueSidebar";

type GroupByMode = BoardGroupByMode;
type ViewMode = BoardViewMode;

const VIEW_MODE_KEY = "megacook.boardViewMode";

function loadInitialViewMode(): ViewMode {
  try {
    const raw = window.localStorage.getItem(VIEW_MODE_KEY);
    if (raw === "board" || raw === "list" || raw === "issue") return raw;
  } catch {
    // ignore
  }
  return "board";
}

interface BoardViewProps {
  ade: AdeSnapshot;
  workspaces: WorkspaceEntry[];
  workspaceFilter: string;
  onChangeWorkspaceFilter: (workspaceId: string) => void;
  pendingCreateWorkspaceId?: string | null;
  onConsumePendingCreate?: () => void;
  onOpenProjects?: () => void;
  projectConfig: ProjectConfig | null;
  selectedIssueId: string | null;
  onSelectIssue: (issueId: string | null) => void;
  onCreateIssue: (req: CreateIssueRequest) => Promise<void>;
  onUpdateIssue: (req: UpdateIssueRequest) => Promise<void>;
  onArchiveStatusIssues: (status: IssueStatus) => Promise<void>;
  onDeleteIssue: (issueId: string) => Promise<void>;
  onAddComment: (req: AddCommentRequest) => Promise<void>;
  onDispatchAgent: (
    issueId: string,
    agentId?: string | null,
    promptNote?: string | null,
    freshSession?: boolean,
  ) => Promise<void>;
  onCancelRun: (runId: string) => Promise<void>;
  onResumeWaitingRunNow: (runId: string) => Promise<void>;
}

const EMPTY_SESSIONS: AdeSnapshot["sessions"] = [];

export function BoardView({
  ade,
  workspaces,
  workspaceFilter,
  onChangeWorkspaceFilter,
  pendingCreateWorkspaceId,
  onConsumePendingCreate,
  onOpenProjects,
  projectConfig,
  selectedIssueId,
  onSelectIssue,
  onCreateIssue,
  onUpdateIssue,
  onArchiveStatusIssues,
  onDeleteIssue,
  onAddComment,
  onDispatchAgent,
  onCancelRun,
  onResumeWaitingRunNow,
}: BoardViewProps) {
  const handleClosePeek = useCallback(() => {
    onSelectIssue(null);
  }, [onSelectIssue]);

  const handleDeleteSelectedIssue = useCallback(
    async (id: string) => {
      await onDeleteIssue(id);
      if (selectedIssueId === id) onSelectIssue(null);
    },
    [onDeleteIssue, onSelectIssue, selectedIssueId],
  );

  const sessionsList = ade.sessions ?? EMPTY_SESSIONS;

  const [viewMode, setViewMode] = useState<ViewMode>(loadInitialViewMode);

  useEffect(() => {
    try {
      window.localStorage.setItem(VIEW_MODE_KEY, viewMode);
    } catch {
      // ignore
    }
  }, [viewMode]);
  const [showArchived, setShowArchived] = useState(false);
  const [groupBy, setGroupBy] = useState<GroupByMode>("status");
  const [search, setSearch] = useState("");
  const [priorityFilter, setPriorityFilter] = useState<IssuePriority | "all">("all");
  const [assigneeFilter, setAssigneeFilter] = useState<string>("all");
  const [visibleStatuses, setVisibleStatuses] = useState<IssueStatus[]>(
    DEFAULT_VISIBLE_STATUSES,
  );
  const [displayPrefs, setDisplayPrefs] =
    useState<CardDisplayPrefs>(DEFAULT_CARD_DISPLAY);
  const [autoDispatchOnMove, setAutoDispatchOnMove] = useState(true);
  const [displayMenuOpen, setDisplayMenuOpen] = useState(false);

  const [createDefaults, setCreateDefaults] = useState<{
    workspaceId?: string;
    status?: IssueStatus;
    priority?: IssuePriority;
    assigneeType?: "human" | "agent" | null;
    assigneeId?: string | null;
  } | null>(null);

  useEffect(() => {
    if (!pendingCreateWorkspaceId) return;
    setCreateDefaults({
      workspaceId: pendingCreateWorkspaceId,
      status: "todo",
    });
    onConsumePendingCreate?.();
  }, [pendingCreateWorkspaceId, onConsumePendingCreate]);

  const [draggingIssueId, setDraggingIssueId] = useState<string | null>(null);

  const sensors = useSensors(
    useSensor(PointerSensor, {
      activationConstraint: { distance: 6 },
    }),
  );

  // Keyboard shortcuts: 'c' to create issue, Escape to close peek / menus
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      const target = e.target as HTMLElement | null;
      const inInput =
        target &&
        (target.tagName === "INPUT" ||
          target.tagName === "TEXTAREA" ||
          target.tagName === "SELECT" ||
          target.isContentEditable);

      if (e.key === "Escape") {
        if (displayMenuOpen) setDisplayMenuOpen(false);
        else if (createDefaults) setCreateDefaults(null);
        else if (selectedIssueId && viewMode !== "issue") onSelectIssue(null);
        return;
      }

      if (!inInput && !e.ctrlKey && !e.metaKey && !e.altKey && e.key.toLowerCase() === "c") {
        e.preventDefault();
        setCreateDefaults({
          workspaceId: workspaceFilter !== "all" ? workspaceFilter : undefined,
          status: "todo",
        });
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [displayMenuOpen, createDefaults, selectedIssueId, viewMode, onSelectIssue, workspaceFilter]);

  const workspaceMap = useMemo(
    () => new Map(workspaces.map((w) => [w.id, w])),
    [workspaces],
  );

  const showWorkspaceBadge =
    workspaces.length > 1 && workspaceFilter === "all" && groupBy !== "project";

  const activeIssueCountByWorkspace = useMemo(() => {
    const map = new Map<string, number>();
    for (const issue of ade.issues) {
      if (Boolean(issue.archived) !== showArchived) continue;
      const wsId = issue.workspaceId || workspaces[0]?.id || "unassigned";
      map.set(wsId, (map.get(wsId) ?? 0) + 1);
    }
    return map;
  }, [ade.issues, showArchived, workspaces]);

  const agentMap = useMemo(
    () => new Map(ade.agents.map((a) => [a.id, a])),
    [ade.agents],
  );

  const activeRunsByIssue = useMemo(() => {
    const map = new Map<string, AgentRun>();
    for (const run of ade.runs) {
      if (run.status === "running" || run.status === "waiting_quota") {
        map.set(run.issueId, run);
      }
    }
    return map;
  }, [ade.runs]);

  const waitingRunsMeta = useMemo(() => {
    let hasWaiting = false;
    let soonestMs = Number.POSITIVE_INFINITY;
    for (const run of activeRunsByIssue.values()) {
      if (run.status === "waiting_quota" && run.quotaWait) {
        hasWaiting = true;
        if (run.quotaWait.resumeAtMs < soonestMs) {
          soonestMs = run.quotaWait.resumeAtMs;
        }
      }
    }
    return { hasWaiting, soonestMs };
  }, [activeRunsByIssue]);

  const [boardNowTick, setBoardNowTick] = useState(() => Date.now());
  useEffect(() => {
    if (!waitingRunsMeta.hasWaiting) return;
    const isSoon = waitingRunsMeta.soonestMs - Date.now() < 120_000;
    const intervalMs = isSoon ? 1000 : 10_000;
    setBoardNowTick(Date.now());
    const t = window.setInterval(() => setBoardNowTick(Date.now()), intervalMs);
    return () => window.clearInterval(t);
  }, [waitingRunsMeta.hasWaiting, waitingRunsMeta.soonestMs]);

  const runCountByIssue = useMemo(() => {
    const map = new Map<string, number>();
    for (const run of ade.runs) {
      map.set(run.issueId, (map.get(run.issueId) ?? 0) + 1);
    }
    return map;
  }, [ade.runs]);

  const filteredIssues = useMemo(() => {
    const q = search.trim().toLowerCase();
    return ade.issues.filter((issue) => {
      if (Boolean(issue.archived) !== showArchived) {
        return false;
      }
      if (workspaceFilter !== "all") {
        const effectiveWsId = issue.workspaceId || workspaces[0]?.id;
        if (effectiveWsId !== workspaceFilter) {
          return false;
        }
      }
      if (priorityFilter !== "all" && issue.priority !== priorityFilter) {
        return false;
      }
      if (assigneeFilter !== "all") {
        if (assigneeFilter === "unassigned") {
          if (issue.assigneeId) return false;
        } else if (assigneeFilter === "human:developer") {
          if (issue.assigneeType !== "human") return false;
        } else if (assigneeFilter.startsWith("agent:")) {
          const aid = assigneeFilter.slice("agent:".length);
          if (issue.assigneeType !== "agent" || issue.assigneeId !== aid) {
            return false;
          }
        }
      }
      if (q) {
        const wsName = issue.workspaceId
          ? workspaceMap.get(issue.workspaceId)?.name ?? ""
          : "";
        const hay = [
          issue.identifier,
          issue.title,
          issue.description,
          wsName,
          ...issue.labels,
        ]
          .join(" ")
          .toLowerCase();
        if (!hay.includes(q)) return false;
      }
      return true;
    });
  }, [
    ade.issues,
    showArchived,
    workspaceFilter,
    workspaces,
    workspaceMap,
    search,
    priorityFilter,
    assigneeFilter,
  ]);

  const archivedCount = useMemo(
    () =>
      ade.issues.filter((i) => {
        if (!i.archived) return false;
        if (workspaceFilter !== "all") {
          const effectiveWsId = i.workspaceId || workspaces[0]?.id;
          if (effectiveWsId !== workspaceFilter) return false;
        }
        return true;
      }).length,
    [ade.issues, workspaceFilter, workspaces],
  );

  const sortedArchivedIssues = useMemo(() => {
    if (!showArchived) return [];
    return [...filteredIssues].sort(
      (a, b) =>
        (b.archivedAtMs ?? b.updatedAtMs) - (a.archivedAtMs ?? a.updatedAtMs),
    );
  }, [showArchived, filteredIssues]);

  const columns: BoardColumnSpec[] = useMemo(() => {
    if (groupBy === "status") {
      return BUILT_IN_STATUS_ORDER.filter((s) => visibleStatuses.includes(s)).map(
        (status) => ({
          id: `col:status:${status}`,
          title: `${STATUS_META[status].label}`,
          subtitle: STATUS_META[status].zhLabel,
          status,
        }),
      );
    }
    if (groupBy === "project") {
      const targetWorkspaces =
        workspaceFilter !== "all"
          ? workspaces.filter((w) => w.id === workspaceFilter)
          : workspaces;
      const cols: BoardColumnSpec[] = targetWorkspaces.map((ws) => ({
        id: `col:workspace:${ws.id}`,
        title: ws.name,
        subtitle: workspaceKindLabel(ws.target.kind),
        workspaceId: ws.id,
        workspace: ws,
      }));
      const knownIds = new Set(workspaces.map((w) => w.id));
      const hasOrphan = filteredIssues.some(
        (i) => !i.workspaceId || !knownIds.has(i.workspaceId),
      );
      if (hasOrphan && workspaceFilter === "all") {
        cols.push({
          id: "col:workspace:unassigned",
          title: "未归属项目",
        });
      }
      return cols;
    }
    if (groupBy === "priority") {
      return PRIORITY_ORDER.map((priority) => ({
        id: `col:priority:${priority}`,
        title: `${PRIORITY_META[priority].zhLabel} (${PRIORITY_META[priority].label})`,
        priority,
      }));
    }
    // groupBy === "assignee"
    const cols: BoardColumnSpec[] = ade.agents.map((a) => ({
      id: `col:agent:${a.id}`,
      title: a.name,
      assigneeType: "agent",
      assigneeId: a.id,
    }));
    cols.push({
      id: "col:human:developer",
      title: "Developer",
      assigneeType: "human",
      assigneeId: "developer",
    });
    cols.push({
      id: "col:unassigned",
      title: "未指派",
      assigneeType: null,
      assigneeId: null,
    });
    return cols;
  }, [groupBy, visibleStatuses, ade.agents, workspaces, workspaceFilter, filteredIssues]);

  const issuesByColumn = useMemo(() => {
    const map = new Map<string, Issue[]>();
    for (const col of columns) {
      map.set(col.id, []);
    }
    for (const issue of filteredIssues) {
      let colId: string;
      if (groupBy === "status") {
        colId = `col:status:${issue.status}`;
      } else if (groupBy === "project") {
        colId =
          issue.workspaceId && workspaceMap.has(issue.workspaceId)
            ? `col:workspace:${issue.workspaceId}`
            : workspaces[0] && map.has(`col:workspace:${workspaces[0].id}`)
              ? `col:workspace:${workspaces[0].id}`
              : "col:workspace:unassigned";
      } else if (groupBy === "priority") {
        colId = `col:priority:${issue.priority}`;
      } else if (issue.assigneeType === "agent" && issue.assigneeId) {
        colId = `col:agent:${issue.assigneeId}`;
      } else if (issue.assigneeType === "human") {
        colId = "col:human:developer";
      } else {
        colId = "col:unassigned";
      }
      const list = map.get(colId);
      if (list) list.push(issue);
    }
    for (const list of map.values()) {
      list.sort((a, b) => a.position - b.position || b.updatedAtMs - a.updatedAtMs);
    }
    return map;
  }, [columns, filteredIssues, groupBy, workspaceMap, workspaces]);

  const draggingIssue = useMemo(
    () => ade.issues.find((i) => i.id === draggingIssueId) ?? null,
    [ade.issues, draggingIssueId],
  );

  const selectedIssue = useMemo(
    () => ade.issues.find((i) => i.id === selectedIssueId) ?? null,
    [ade.issues, selectedIssueId],
  );

  // In Issue-centric view, auto-select an Issue so the main stage is always ready
  useEffect(() => {
    if (viewMode !== "issue") return;
    if (selectedIssue) return;
    const pool = showArchived
      ? sortedArchivedIssues
      : columns.flatMap((c) => issuesByColumn.get(c.id) ?? []);
    if (pool.length === 0) return;
    const runningCandidate = pool.find((i) => activeRunsByIssue.has(i.id));
    onSelectIssue((runningCandidate ?? pool[0]).id);
  }, [
    viewMode,
    selectedIssue,
    showArchived,
    sortedArchivedIssues,
    columns,
    issuesByColumn,
    activeRunsByIssue,
    onSelectIssue,
  ]);

  const activeRuns = useMemo(
    () => ade.runs.filter((r) => r.status === "running"),
    [ade.runs],
  );

  const findColumnIdForTarget = (overId: string): string | null => {
    if (columns.some((c) => c.id === overId)) return overId;
    for (const [colId, list] of issuesByColumn.entries()) {
      if (list.some((i) => i.id === overId)) return colId;
    }
    return null;
  };

  const handleDragStart = (evt: DragStartEvent) => {
    setDraggingIssueId(String(evt.active.id));
  };

  const handleDragEnd = (evt: DragEndEvent) => {
    setDraggingIssueId(null);
    const { active, over } = evt;
    if (!over) return;

    const issueId = String(active.id);
    const issue = ade.issues.find((i) => i.id === issueId);
    if (!issue) return;

    const targetColId = findColumnIdForTarget(String(over.id));
    if (!targetColId) return;

    const targetCol = columns.find((c) => c.id === targetColId);
    if (!targetCol) return;

    if (groupBy === "status" && targetCol.status) {
      if (targetCol.status === issue.status) return;
      void onUpdateIssue({
        id: issue.id,
        status: targetCol.status,
        autoDispatch: autoDispatchOnMove,
      });
    } else if (groupBy === "project" && targetCol.workspaceId) {
      if (targetCol.workspaceId === issue.workspaceId) return;
      void onUpdateIssue({
        id: issue.id,
        workspaceId: targetCol.workspaceId,
      });
    } else if (groupBy === "priority" && targetCol.priority) {
      if (targetCol.priority === issue.priority) return;
      void onUpdateIssue({
        id: issue.id,
        priority: targetCol.priority,
      });
    } else if (groupBy === "assignee") {
      const same =
        issue.assigneeType === (targetCol.assigneeType ?? null) &&
        issue.assigneeId === (targetCol.assigneeId ?? null);
      if (same) return;
      void onUpdateIssue({
        id: issue.id,
        updateAssignee: true,
        assigneeType: targetCol.assigneeType ?? null,
        assigneeId: targetCol.assigneeId ?? null,
        autoDispatch: autoDispatchOnMove,
      });
    }
  };

  const toggleStatusColumn = (status: IssueStatus) => {
    setVisibleStatuses((prev) =>
      prev.includes(status)
        ? prev.length > 1
          ? prev.filter((s) => s !== status)
          : prev
        : [...prev, status],
    );
  };

  if (viewMode === "issue") {
    const searchPlaceholder = `搜索 ${projectConfig?.issuePrefix || "TASK"}-1 / 标题...`;
    return (
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <DndContext
          sensors={sensors}
          collisionDetection={closestCorners}
          onDragStart={handleDragStart}
          onDragEnd={handleDragEnd}
        >
          <IssueSidebar
            viewMode={viewMode}
            onChangeViewMode={setViewMode}
            columns={columns}
            issuesByColumn={issuesByColumn}
            archivedIssues={sortedArchivedIssues}
            archivedCount={archivedCount}
            showArchived={showArchived}
            onToggleArchived={() => setShowArchived((v) => !v)}
            totalFilteredCount={filteredIssues.length}
            search={search}
            onChangeSearch={setSearch}
            searchPlaceholder={searchPlaceholder}
            groupBy={groupBy}
            onChangeGroupBy={setGroupBy}
            priorityFilter={priorityFilter}
            onChangePriorityFilter={setPriorityFilter}
            assigneeFilter={assigneeFilter}
            onChangeAssigneeFilter={setAssigneeFilter}
            visibleStatuses={visibleStatuses}
            onToggleStatusColumn={toggleStatusColumn}
            autoDispatchOnMove={autoDispatchOnMove}
            onChangeAutoDispatchOnMove={setAutoDispatchOnMove}
            workspaces={workspaces}
            workspaceFilter={workspaceFilter}
            onChangeWorkspaceFilter={onChangeWorkspaceFilter}
            agents={ade.agents}
            agentMap={agentMap}
            activeRunsByIssue={activeRunsByIssue}
            runCountByIssue={runCountByIssue}
            selectedIssueId={selectedIssueId}
            nowTick={boardNowTick}
            onSelectIssue={(id) => onSelectIssue(id)}
            onCreateIssue={(col) =>
              setCreateDefaults({
                workspaceId:
                  col?.workspaceId ??
                  (workspaceFilter !== "all" ? workspaceFilter : undefined),
                status: col?.status ?? "todo",
                priority: col?.priority ?? "medium",
                assigneeType: col?.assigneeType,
                assigneeId: col?.assigneeId,
              })
            }
            onArchiveColumn={(status) => void onArchiveStatusIssues(status)}
            onRestoreArchived={(issueId) =>
              void onUpdateIssue({ id: issueId, archived: false })
            }
            onDispatchIssue={(issue) =>
              void onDispatchAgent(issue.id, issue.assigneeId)
            }
            onCancelRun={(runId) => void onCancelRun(runId)}
          />

          <DragOverlay dropAnimation={null}>
            {draggingIssue ? (
              <div className="w-[272px] overflow-hidden rounded-lg border border-sky-500/45 bg-zinc-950/95 opacity-95 shadow-2xl">
                <SidebarIssueRowContent
                  issue={draggingIssue}
                  workspace={
                    draggingIssue.workspaceId
                      ? workspaceMap.get(draggingIssue.workspaceId)
                      : undefined
                  }
                  showWorkspaceBadge={showWorkspaceBadge}
                  agentMap={agentMap}
                  activeRun={activeRunsByIssue.get(draggingIssue.id)}
                  runCount={runCountByIssue.get(draggingIssue.id) ?? 0}
                  selected={false}
                  nowTick={boardNowTick}
                  onSelect={() => {}}
                  onDispatch={() => {}}
                  onCancelRun={() => {}}
                />
              </div>
            ) : null}
          </DragOverlay>
        </DndContext>

        {/* Main Issue-Centric Stage */}
        {selectedIssue ? (
          <IssuePeek
            variant="embedded"
            issue={selectedIssue}
            workspaces={workspaces}
            agents={ade.agents}
            runtimes={ade.runtimes}
            runs={ade.runs}
            sessions={sessionsList}
            presetLabels={projectConfig?.presetLabels}
            onClose={handleClosePeek}
            onUpdate={onUpdateIssue}
            onDelete={handleDeleteSelectedIssue}
            onAddComment={onAddComment}
            onDispatchAgent={onDispatchAgent}
            onCancelRun={onCancelRun}
            onResumeWaitingRunNow={onResumeWaitingRunNow}
          />
        ) : (
          <div className="flex min-w-0 flex-1 flex-col items-center justify-center gap-3 bg-zinc-950 p-8 text-center">
            <div className="flex h-11 w-11 items-center justify-center rounded-2xl bg-zinc-900 ring-1 ring-zinc-800">
              <PanelLeft className="h-5 w-5 text-zinc-500" />
            </div>
            <div className="space-y-1">
              <h3 className="text-sm font-semibold text-zinc-200">
                {filteredIssues.length === 0 ? "没有匹配的 Issue" : "从左侧边栏选择一个 Issue"}
              </h3>
              <p className="max-w-sm text-xs text-zinc-500">
                {filteredIssues.length === 0
                  ? "可新建一个任务，或调整左侧边栏的搜索与筛选条件。"
                  : "左侧窄边栏支持拖拽分组、快速派发、筛选与新建，右侧专注处理当前 Issue。"}
              </p>
            </div>
            <div className="flex items-center gap-2">
              {(search ||
                priorityFilter !== "all" ||
                assigneeFilter !== "all" ||
                workspaceFilter !== "all") && (
                <button
                  type="button"
                  onClick={() => {
                    setSearch("");
                    setPriorityFilter("all");
                    setAssigneeFilter("all");
                    onChangeWorkspaceFilter("all");
                  }}
                  className="rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
                >
                  清空筛选
                </button>
              )}
              <button
                type="button"
                onClick={() =>
                  setCreateDefaults({
                    workspaceId:
                      workspaceFilter !== "all" ? workspaceFilter : undefined,
                    status: "todo",
                  })
                }
                className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-3.5 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
              >
                <Plus className="h-3.5 w-3.5" />
                新建 Issue
              </button>
            </div>
          </div>
        )}

        {/* Create Issue Modal */}
        {createDefaults && (
          <CreateIssueModal
            workspaces={workspaces}
            agents={ade.agents}
            runtimes={ade.runtimes}
            presetLabels={projectConfig?.presetLabels}
            defaults={createDefaults}
            onClose={() => setCreateDefaults(null)}
            onCreate={onCreateIssue}
          />
        )}
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 overflow-hidden">
      {/* Main Board / List Canvas — clicking board area auto-collapses open Issue detail */}
      <div
        onClick={(e) => {
          if (!selectedIssueId || draggingIssue) return;
          const target = e.target as HTMLElement | null;
          if (
            target?.closest(
              "[data-issue-card], button, input, select, textarea, a",
            )
          ) {
            return;
          }
          onSelectIssue(null);
        }}
        className="flex min-w-0 flex-1 flex-col overflow-hidden"
      >
        {/* Board Header Toolbar */}
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800/80 bg-zinc-950/90 px-4 py-2.5">
          {/* Left: View title + search + filters */}
          <div className="flex flex-wrap items-center gap-2">
            <div className="flex items-center gap-2 pr-1">
              <h2 className="text-sm font-semibold text-zinc-100">
                Agent 任务看板
              </h2>
              <span className="rounded-md bg-zinc-900 px-1.5 py-0.5 font-mono text-[11px] text-zinc-400 ring-1 ring-zinc-800">
                {filteredIssues.length}
              </span>
            </div>

            {/* Search */}
            <div className="relative w-44 sm:w-52">
              <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
              <input
                type="text"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                placeholder={`搜索 ${projectConfig?.issuePrefix || "TASK"}-1 / 标题 / 标签...`}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-900/90 py-1 pr-6 pl-8 text-xs text-zinc-200 placeholder-zinc-500 outline-none focus:border-sky-500/60"
              />
              {search && (
                <button
                  type="button"
                  onClick={() => setSearch("")}
                  className="absolute top-1/2 right-1.5 -translate-y-1/2 text-zinc-500 hover:text-zinc-200"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>

            {/* Priority Filter */}
            <select
              value={priorityFilter}
              onChange={(e) =>
                setPriorityFilter(e.target.value as IssuePriority | "all")
              }
              className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-xs text-zinc-300 outline-none focus:border-sky-500"
            >
              <option value="all">全部优先级</option>
              {PRIORITY_ORDER.map((p) => (
                <option key={p} value={p}>
                  {PRIORITY_META[p].zhLabel}
                </option>
              ))}
            </select>

            {/* Assignee Filter */}
            <select
              value={assigneeFilter}
              onChange={(e) => setAssigneeFilter(e.target.value)}
              className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-xs text-zinc-300 outline-none focus:border-sky-500"
            >
              <option value="all">全部负责人</option>
              <option value="unassigned">未指派</option>
              <option value="human:developer">Developer</option>
              {ade.agents.map((a) => (
                <option key={a.id} value={`agent:${a.id}`}>
                  🤖 {a.name}
                </option>
              ))}
            </select>
          </div>

          {/* Right: Live Working Agents + GroupBy + View Toggle + Display + Create */}
          <div className="flex items-center gap-2">
            {/* Live Working Agents Presence */}
            {activeRuns.length > 0 && (
              <button
                type="button"
                onClick={() => onSelectIssue(activeRuns[0].issueId)}
                className="flex items-center gap-1.5 rounded-lg bg-sky-500/15 px-2.5 py-1 text-xs font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25"
                title="点击查看正在执行的 Issue"
              >
                <Loader2 className="h-3.5 w-3.5 animate-spin" />
                <span>{activeRuns.length} 个 Agent 执行中</span>
              </button>
            )}

            {/* Archived Toggle */}
            {(archivedCount > 0 || showArchived) && (
              <button
                type="button"
                onClick={() => setShowArchived((v) => !v)}
                className={`flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium ring-1 transition ${
                  showArchived
                    ? "bg-amber-500/15 text-amber-200 ring-amber-500/40"
                    : "bg-zinc-900 text-zinc-300 ring-zinc-800 hover:bg-zinc-800"
                }`}
                title={showArchived ? "返回活跃任务看板" : "查看已归档任务"}
              >
                <Archive className="h-3.5 w-3.5" />
                <span>已归档</span>
                <span className="rounded bg-zinc-800/90 px-1 font-mono text-[10px] text-zinc-300">
                  {archivedCount}
                </span>
              </button>
            )}

            {/* Group By */}
            {!showArchived && (
              <select
                value={groupBy}
                onChange={(e) => setGroupBy(e.target.value as GroupByMode)}
                className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-xs text-zinc-300 outline-none focus:border-sky-500"
                title="分组维度"
              >
                <option value="status">按状态分组</option>
                <option value="project">按项目分组</option>
                <option value="assignee">按 Agent / 负责人</option>
                <option value="priority">按优先级分组</option>
              </select>
            )}

            {/* View Mode Toggle: Board / List / Issue Focus */}
            <div className="flex items-center rounded-lg bg-zinc-900 p-0.5 ring-1 ring-zinc-800">
              <button
                type="button"
                onClick={() => setViewMode("board")}
                title="看板视图"
                className={`flex items-center gap-1 rounded-md px-2 py-1 text-xs transition ${
                  viewMode === "board"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                <Columns3 className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setViewMode("list")}
                title="列表视图"
                className={`flex items-center gap-1 rounded-md px-2 py-1 text-xs transition ${
                  viewMode === "list"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                <LayoutList className="h-3.5 w-3.5" />
              </button>
              <button
                type="button"
                onClick={() => setViewMode("issue")}
                title="Issue 专注视图（左侧窄边栏操作看板）"
                className={`flex items-center gap-1 rounded-md px-2 py-1 text-xs transition ${
                  (viewMode as ViewMode) === "issue"
                    ? "bg-sky-500/20 text-sky-300"
                    : "text-zinc-500 hover:text-zinc-200"
                }`}
              >
                <PanelLeft className="h-3.5 w-3.5" />
                <span className="hidden md:inline">Issue</span>
              </button>
            </div>

            {/* Display Options Popover */}
            <div className="relative">
              <button
                type="button"
                onClick={() => setDisplayMenuOpen((v) => !v)}
                className={`flex items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs font-medium ring-1 transition ${
                  displayMenuOpen
                    ? "bg-zinc-800 text-zinc-100 ring-zinc-700"
                    : "bg-zinc-900 text-zinc-300 ring-zinc-800 hover:bg-zinc-800"
                }`}
              >
                <SlidersHorizontal className="h-3.5 w-3.5" />
                <span className="hidden sm:inline">显示</span>
              </button>

              {displayMenuOpen && (
                <div className="absolute right-0 z-40 mt-1.5 w-64 rounded-xl border border-zinc-800 bg-zinc-950 p-3 shadow-2xl">
                  <div className="space-y-3">
                    <div>
                      <div className="mb-1.5 text-[11px] font-semibold text-zinc-400">
                        工作流自动化
                      </div>
                      <label className="flex cursor-pointer items-center justify-between gap-2 rounded-lg bg-zinc-900/70 px-2.5 py-2 text-xs text-zinc-200">
                        <span className="flex items-center gap-1.5">
                          <Sparkles className="h-3.5 w-3.5 text-sky-400" />
                          拖拽移出 Backlog 自动派发
                        </span>
                        <input
                          type="checkbox"
                          checked={autoDispatchOnMove}
                          onChange={(e) =>
                            setAutoDispatchOnMove(e.target.checked)
                          }
                          className="h-3.5 w-3.5 accent-sky-500"
                        />
                      </label>
                    </div>

                    {groupBy === "status" && (
                      <div>
                        <div className="mb-1.5 text-[11px] font-semibold text-zinc-400">
                          显示状态列
                        </div>
                        <div className="flex flex-wrap gap-1">
                          {BUILT_IN_STATUS_ORDER.map((s) => {
                            const active = visibleStatuses.includes(s);
                            return (
                              <button
                                key={s}
                                type="button"
                                onClick={() => toggleStatusColumn(s)}
                                className={`rounded-md px-2 py-0.5 text-[11px] transition ${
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

                    <div>
                      <div className="mb-1.5 text-[11px] font-semibold text-zinc-400">
                        卡片字段
                      </div>
                      <div className="grid grid-cols-2 gap-1.5 text-xs">
                        {(
                          [
                            ["workspace", "所属项目"],
                            ["priority", "优先级"],
                            ["assignee", "负责人"],
                            ["labels", "标签"],
                            ["description", "描述摘要"],
                            ["updatedAt", "更新时间"],
                          ] as Array<[keyof CardDisplayPrefs, string]>
                        ).map(([key, label]) => (
                          <label
                            key={key}
                            className="flex cursor-pointer items-center gap-1.5 rounded bg-zinc-900/60 px-2 py-1 text-[11px] text-zinc-300"
                          >
                            <input
                              type="checkbox"
                              checked={displayPrefs[key]}
                              onChange={(e) =>
                                setDisplayPrefs((prev) => ({
                                  ...prev,
                                  [key]: e.target.checked,
                                }))
                              }
                              className="h-3 w-3 accent-sky-500"
                            />
                            <span>{label}</span>
                          </label>
                        ))}
                      </div>
                    </div>
                  </div>
                </div>
              )}
            </div>

            {/* New Issue CTA */}
            <button
              type="button"
              onClick={() =>
                setCreateDefaults({
                  workspaceId:
                    workspaceFilter !== "all" ? workspaceFilter : undefined,
                  status: "todo",
                })
              }
              title="新建 Issue (快捷键 C)"
              className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-3 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
            >
              <Plus className="h-3.5 w-3.5" />
              <span>新建 Issue</span>
            </button>
          </div>
        </div>

        {/* Project Filter Pill Bar */}
        {workspaces.length > 0 && (
          <div className="flex items-center justify-between gap-2 border-b border-zinc-800/70 bg-zinc-950/60 px-4 py-1.5">
            <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto">
              <button
                type="button"
                onClick={() => onChangeWorkspaceFilter("all")}
                className={`inline-flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1 text-[11px] font-medium transition ${
                  workspaceFilter === "all"
                    ? "bg-zinc-800 text-zinc-100 ring-1 ring-zinc-700"
                    : "text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200"
                }`}
              >
                <FolderGit2 className="h-3 w-3 text-zinc-400" />
                <span>全部项目</span>
                <span className="rounded bg-zinc-900/90 px-1 font-mono text-[10px] text-zinc-400">
                  {ade.issues.filter((i) => Boolean(i.archived) === showArchived).length}
                </span>
              </button>

              {workspaces.map((ws) => {
                const active = workspaceFilter === ws.id;
                const color = getWorkspaceColorMeta(ws.color);
                const count = activeIssueCountByWorkspace.get(ws.id) ?? 0;
                return (
                  <button
                    key={ws.id}
                    type="button"
                    onClick={() =>
                      onChangeWorkspaceFilter(active ? "all" : ws.id)
                    }
                    title={`${ws.name} (${workspaceKindLabel(ws.target.kind)})`}
                    className={`inline-flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1 text-[11px] font-medium transition ${
                      active
                        ? `${color.pill} ring-1`
                        : "text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200"
                    }`}
                  >
                    <span className={`h-1.5 w-1.5 rounded-full ${color.dot}`} />
                    {ws.target.kind === "ssh" && (
                      <Server className="h-2.5 w-2.5 opacity-75" />
                    )}
                    {ws.target.kind === "codex_cloud" && (
                      <Cloud className="h-2.5 w-2.5 opacity-75" />
                    )}
                    <span className="max-w-36 truncate">{ws.name}</span>
                    <span className="rounded bg-zinc-950/60 px-1 font-mono text-[10px] opacity-80">
                      {count}
                    </span>
                  </button>
                );
              })}
            </div>

            {onOpenProjects && (
              <button
                type="button"
                onClick={onOpenProjects}
                className="shrink-0 rounded-md px-2 py-1 text-[11px] text-zinc-500 transition hover:bg-zinc-900 hover:text-sky-300"
              >
                管理项目 →
              </button>
            )}
          </div>
        )}

        {/* Archived View OR Board Canvas OR List View */}
        {showArchived ? (
          <div className="min-h-0 flex-1 overflow-y-auto p-4">
            <div className="mx-auto max-w-5xl space-y-3">
              <div className="flex items-center justify-between gap-2">
                <div className="flex items-center gap-2 text-xs text-zinc-400">
                  <Archive className="h-3.5 w-3.5 text-amber-400" />
                  <span>
                    已归档任务 ({sortedArchivedIssues.length}) — 完整保留讨论与 Agent 执行记录，点击可随时查看或恢复
                  </span>
                </div>
                <button
                  type="button"
                  onClick={() => setShowArchived(false)}
                  className="rounded-lg bg-zinc-900 px-2.5 py-1 text-xs text-zinc-300 ring-1 ring-zinc-800 hover:bg-zinc-800"
                >
                  返回看板
                </button>
              </div>

              {sortedArchivedIssues.length === 0 ? (
                <div className="rounded-2xl border border-dashed border-zinc-800 bg-zinc-900/30 py-14 text-center text-xs text-zinc-500">
                  暂无已归档的任务
                </div>
              ) : (
                <div className="overflow-hidden rounded-xl border border-zinc-800/80 bg-zinc-900/35 divide-y divide-zinc-800/60">
                  {sortedArchivedIssues.map((issue) => {
                    const agent =
                      issue.assigneeType === "agent" && issue.assigneeId
                        ? agentMap.get(issue.assigneeId)
                        : undefined;
                    return (
                      <div
                        key={issue.id}
                        data-issue-card="true"
                        onClick={() => onSelectIssue(issue.id)}
                        className={`flex cursor-pointer items-center justify-between gap-3 px-3.5 py-2.5 text-xs transition hover:bg-zinc-900/80 ${
                          selectedIssueId === issue.id ? "bg-sky-500/10" : ""
                        }`}
                      >
                        <div className="flex min-w-0 flex-1 items-center gap-2.5">
                          <StatusIcon status={issue.status} />
                          <span className="shrink-0 font-mono text-[11px] text-zinc-500">
                            {issue.identifier}
                          </span>
                          <span className="truncate font-medium text-zinc-200">
                            {issue.title}
                          </span>
                          <div className="hidden items-center gap-1 md:flex">
                            {issue.labels.slice(0, 2).map((l) => (
                              <span
                                key={l}
                                className={`rounded px-1.5 py-0.5 text-[10px] ${labelChipStyle(l)}`}
                              >
                                {l}
                              </span>
                            ))}
                          </div>
                        </div>

                        <div className="flex shrink-0 items-center gap-3">
                          {agent ? (
                            <span className="inline-flex items-center gap-1.5 text-[11px] text-zinc-400">
                              <AgentAvatar agent={agent} size="xs" />
                              <span>{agent.name}</span>
                            </span>
                          ) : issue.assigneeType === "human" ? (
                            <span className="inline-flex items-center gap-1.5 text-[11px] text-zinc-400">
                              <HumanAvatar size="xs" />
                              <span>Developer</span>
                            </span>
                          ) : null}
                          <span className="w-20 text-right text-[10px] text-zinc-500">
                            {formatRelativeTime(
                              issue.archivedAtMs ?? issue.updatedAtMs,
                            )}
                          </span>
                          <button
                            type="button"
                            onClick={(e) => {
                              e.stopPropagation();
                              void onUpdateIssue({
                                id: issue.id,
                                archived: false,
                              });
                            }}
                            title="恢复到看板"
                            className="inline-flex items-center gap-1 rounded-md bg-zinc-800 px-2 py-1 text-[11px] font-medium text-zinc-200 ring-1 ring-zinc-700 transition hover:bg-sky-500/20 hover:text-sky-200 hover:ring-sky-500/40"
                          >
                            <ArchiveRestore className="h-3 w-3" />
                            恢复
                          </button>
                        </div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        ) : viewMode === "board" ? (
          <DndContext
            sensors={sensors}
            collisionDetection={closestCorners}
            onDragStart={handleDragStart}
            onDragEnd={handleDragEnd}
          >
            <div className="flex min-h-0 flex-1 gap-3 overflow-x-auto overflow-y-hidden p-4">
              {columns.map((col) => {
                const colIssues = issuesByColumn.get(col.id) ?? [];
                const handoffAgentId = col.status
                  ? ade.handoffs[col.status]
                  : undefined;
                const handoffAgent = handoffAgentId
                  ? agentMap.get(handoffAgentId)
                  : undefined;

                return (
                  <BoardColumn
                    key={col.id}
                    column={col}
                    issues={colIssues}
                    workspaceMap={workspaceMap}
                    showWorkspaceBadge={showWorkspaceBadge}
                    agentMap={agentMap}
                    handoffAgent={handoffAgent}
                    activeRunsByIssue={activeRunsByIssue}
                    runCountByIssue={runCountByIssue}
                    selectedIssueId={selectedIssueId}
                    displayPrefs={displayPrefs}
                    autoDispatchOnMove={autoDispatchOnMove}
                    nowTick={boardNowTick}
                    onSelectIssue={(id) => onSelectIssue(id)}
                    onCreateInColumn={(c) =>
                      setCreateDefaults({
                        workspaceId:
                          c.workspaceId ??
                          (workspaceFilter !== "all"
                            ? workspaceFilter
                            : undefined),
                        status: c.status ?? "todo",
                        priority: c.priority ?? "medium",
                        assigneeType: c.assigneeType,
                        assigneeId: c.assigneeId,
                      })
                    }
                    onArchiveColumn={(status) =>
                      void onArchiveStatusIssues(status)
                    }
                    onDispatchIssue={(issue) =>
                      void onDispatchAgent(issue.id, issue.assigneeId)
                    }
                    onCancelRun={(runId) => void onCancelRun(runId)}
                  />
                );
              })}
            </div>

            <DragOverlay dropAnimation={null}>
              {draggingIssue ? (
                <div className="w-[276px] rotate-[1.5deg] opacity-95 shadow-2xl">
                  <BoardCardContent
                    issue={draggingIssue}
                    workspace={
                      draggingIssue.workspaceId
                        ? workspaceMap.get(draggingIssue.workspaceId)
                        : undefined
                    }
                    showWorkspaceBadge={showWorkspaceBadge}
                    agentMap={agentMap}
                    activeRun={activeRunsByIssue.get(draggingIssue.id)}
                    runCount={runCountByIssue.get(draggingIssue.id) ?? 0}
                    selected={false}
                    displayPrefs={displayPrefs}
                    nowTick={boardNowTick}
                  />
                </div>
              ) : null}
            </DragOverlay>
          </DndContext>
        ) : (
          /* List View (compact grouped table honoring groupBy: status / project / assignee / priority) */
          <div className="min-h-0 flex-1 overflow-y-auto p-4">
            <div className="space-y-4">
              {columns.map((col) => {
                const list = issuesByColumn.get(col.id) ?? [];
                if (list.length === 0) return null;
                const colAgent =
                  col.assigneeType === "agent" && col.assigneeId
                    ? agentMap.get(col.assigneeId)
                    : undefined;
                return (
                  <div
                    key={col.id}
                    className="overflow-hidden rounded-xl border border-zinc-800/80 bg-zinc-900/35"
                  >
                    <div className="flex items-center justify-between border-b border-zinc-800/70 bg-zinc-900/60 px-3.5 py-2">
                      <div className="flex items-center gap-2">
                        {col.status && <StatusIcon status={col.status} />}
                        {col.priority && <PriorityIcon priority={col.priority} />}
                        {col.workspace && (
                          <span
                            className={`h-2.5 w-2.5 rounded-full ${getWorkspaceColorMeta(col.workspace.color).dot}`}
                          />
                        )}
                        {colAgent && <AgentAvatar agent={colAgent} size="xs" />}
                        {col.assigneeType === "human" && <HumanAvatar size="xs" />}
                        <span className="text-xs font-semibold text-zinc-100">
                          {col.title}
                        </span>
                        {col.subtitle && (
                          <span className="text-[11px] text-zinc-500">
                            {col.subtitle}
                          </span>
                        )}
                        <span className="rounded bg-zinc-800 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                          {list.length}
                        </span>
                      </div>
                      <button
                        type="button"
                        onClick={() =>
                          setCreateDefaults({
                            workspaceId:
                              col.workspaceId ??
                              (workspaceFilter !== "all"
                                ? workspaceFilter
                                : undefined),
                            status: col.status ?? "todo",
                            priority: col.priority ?? "medium",
                            assigneeType: col.assigneeType,
                            assigneeId: col.assigneeId,
                          })
                        }
                        className="rounded p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
                      >
                        <Plus className="h-3.5 w-3.5" />
                      </button>
                    </div>
                    <div className="divide-y divide-zinc-800/60">
                      {list.map((issue) => {
                        const agent =
                          issue.assigneeType === "agent" && issue.assigneeId
                            ? agentMap.get(issue.assigneeId)
                            : undefined;
                        const issueWs = issue.workspaceId
                          ? workspaceMap.get(issue.workspaceId)
                          : undefined;
                        const activeRun = activeRunsByIssue.get(issue.id);
                        return (
                          <div
                            key={issue.id}
                            data-issue-card="true"
                            onClick={() => onSelectIssue(issue.id)}
                            className={`flex cursor-pointer items-center justify-between gap-3 px-3.5 py-2.5 text-xs transition hover:bg-zinc-900/80 ${
                              selectedIssueId === issue.id
                                ? "bg-sky-500/10"
                                : ""
                            }`}
                          >
                            <div className="flex min-w-0 flex-1 items-center gap-2.5">
                              {groupBy !== "status" && (
                                <StatusIcon status={issue.status} />
                              )}
                              <PriorityIcon priority={issue.priority} />
                              <span className="shrink-0 font-mono text-[11px] text-zinc-500">
                                {issue.identifier}
                              </span>
                              {showWorkspaceBadge && issueWs && (
                                <span
                                  className={`inline-flex max-w-[112px] shrink-0 items-center gap-1 truncate rounded px-1.5 py-0.5 text-[10px] font-medium ring-1 ${getWorkspaceColorMeta(issueWs.color).pill}`}
                                >
                                  <span
                                    className={`h-1.5 w-1.5 shrink-0 rounded-full ${getWorkspaceColorMeta(issueWs.color).dot}`}
                                  />
                                  <span className="truncate">{issueWs.name}</span>
                                </span>
                              )}
                              <span className="truncate font-medium text-zinc-100">
                                {issue.title}
                              </span>
                              <div className="hidden items-center gap-1 md:flex">
                                {issue.labels.slice(0, 2).map((l) => (
                                  <span
                                    key={l}
                                    className={`rounded px-1.5 py-0.5 text-[10px] ${labelChipStyle(l)}`}
                                  >
                                    {l}
                                  </span>
                                ))}
                              </div>
                            </div>

                            <div className="flex shrink-0 items-center gap-3">
                              {activeRun &&
                                (activeRun.status === "waiting_quota" ? (
                                  <span className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] text-amber-300 ring-1 ring-amber-500/30">
                                    <Clock className="h-2.5 w-2.5" />
                                    {activeRun.quotaWait
                                      ? `冷却 ${formatCountdownMs(activeRun.quotaWait.resumeAtMs, boardNowTick)}`
                                      : "额度冷却"}
                                  </span>
                                ) : (
                                  <span className="inline-flex items-center gap-1 rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] text-sky-300">
                                    <Loader2 className="h-2.5 w-2.5 animate-spin" />
                                    运行中
                                  </span>
                                ))}
                              {agent ? (
                                <span className="inline-flex items-center gap-1.5 text-[11px] text-zinc-300">
                                  <AgentAvatar
                                    agent={agent}
                                    size="xs"
                                    working={Boolean(activeRun)}
                                  />
                                  <span>{agent.name}</span>
                                </span>
                              ) : issue.assigneeType === "human" ? (
                                <span className="inline-flex items-center gap-1.5 text-[11px] text-zinc-300">
                                  <HumanAvatar size="xs" />
                                  <span>Developer</span>
                                </span>
                              ) : (
                                <span className="text-[11px] text-zinc-600">
                                  未指派
                                </span>
                              )}
                              <span className="w-16 text-right text-[10px] text-zinc-500">
                                {formatRelativeTime(issue.updatedAtMs)}
                              </span>
                            </div>
                          </div>
                        );
                      })}
                    </div>
                  </div>
                );
              })}
            </div>
          </div>
        )}
      </div>

      {/* Right-side Issue Peek Drawer */}
      {selectedIssue && (
        <IssuePeek
          issue={selectedIssue}
          workspaces={workspaces}
          agents={ade.agents}
          runtimes={ade.runtimes}
          runs={ade.runs}
          sessions={sessionsList}
          presetLabels={projectConfig?.presetLabels}
          onClose={handleClosePeek}
          onUpdate={onUpdateIssue}
          onDelete={handleDeleteSelectedIssue}
          onAddComment={onAddComment}
          onDispatchAgent={onDispatchAgent}
          onCancelRun={onCancelRun}
          onResumeWaitingRunNow={onResumeWaitingRunNow}
        />
      )}

      {/* Create Issue Modal */}
      {createDefaults && (
        <CreateIssueModal
          workspaces={workspaces}
          agents={ade.agents}
          runtimes={ade.runtimes}
          presetLabels={projectConfig?.presetLabels}
          defaults={createDefaults}
          onClose={() => setCreateDefaults(null)}
          onCreate={onCreateIssue}
        />
      )}
    </div>
  );
}
