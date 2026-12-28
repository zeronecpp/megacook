import { memo } from "react";
import { useDroppable } from "@dnd-kit/core";
import {
  SortableContext,
  verticalListSortingStrategy,
} from "@dnd-kit/sortable";
import { Archive, Cloud, FolderGit2, Plus, Server, Sparkles, UserMinus } from "lucide-react";
import type {
  AgentProfile,
  AgentRun,
  Issue,
  IssuePriority,
  IssueStatus,
  WorkspaceEntry,
} from "../../types";
import { STATUS_META } from "./config";
import { AgentAvatar, HumanAvatar, PriorityIcon, StatusIcon } from "./Glyphs";
import {
  DraggableBoardCard,
  type CardDisplayPrefs,
} from "./BoardCard";
import { getWorkspaceColorMeta } from "../workspaceMeta";

export interface BoardColumnSpec {
  id: string;
  title: string;
  subtitle?: string;
  status?: IssueStatus;
  priority?: IssuePriority;
  assigneeType?: "human" | "agent" | null;
  assigneeId?: string | null;
  workspaceId?: string;
  workspace?: WorkspaceEntry;
}

interface BoardColumnProps {
  column: BoardColumnSpec;
  issues: Issue[];
  workspaceMap?: Map<string, WorkspaceEntry>;
  showWorkspaceBadge?: boolean;
  agentMap: Map<string, AgentProfile>;
  handoffAgent?: AgentProfile;
  activeRunsByIssue: Map<string, AgentRun>;
  runCountByIssue: Map<string, number>;
  selectedIssueId: string | null;
  displayPrefs: CardDisplayPrefs;
  autoDispatchOnMove: boolean;
  nowTick?: number;
  onSelectIssue: (issueId: string) => void;
  onCreateInColumn: (column: BoardColumnSpec) => void;
  onArchiveColumn?: (status: IssueStatus) => void;
  onDispatchIssue: (issue: Issue) => void;
  onCancelRun: (runId: string) => void;
}

export const BoardColumn = memo(function BoardColumn({
  column,
  issues,
  workspaceMap,
  showWorkspaceBadge = true,
  agentMap,
  handoffAgent,
  activeRunsByIssue,
  runCountByIssue,
  selectedIssueId,
  displayPrefs,
  autoDispatchOnMove,
  nowTick,
  onSelectIssue,
  onCreateInColumn,
  onArchiveColumn,
  onDispatchIssue,
  onCancelRun,
}: BoardColumnProps) {
  const { setNodeRef, isOver } = useDroppable({ id: column.id });

  const columnAgent =
    column.assigneeType === "agent" && column.assigneeId
      ? agentMap.get(column.assigneeId)
      : undefined;

  const borderTint = column.status
    ? STATUS_META[column.status].columnTint
    : "border-zinc-800/80";

  return (
    <div
      className={`flex h-full w-[292px] shrink-0 flex-col rounded-2xl border bg-zinc-950/75 transition-colors ${
        isOver
          ? "border-sky-500/60 bg-sky-500/[0.04]"
          : `${borderTint}`
      }`}
    >
      {/* Column Header */}
      <div className="flex items-center justify-between gap-2 px-3 pt-3 pb-2">
        <div className="flex min-w-0 items-center gap-2">
          {column.status ? (
            <StatusIcon status={column.status} className="h-3.5 w-3.5 shrink-0" />
          ) : column.priority ? (
            <PriorityIcon priority={column.priority} className="h-3.5 w-3.5 shrink-0" />
          ) : column.workspace ? (
            <span
              className={`inline-flex h-4 w-4 shrink-0 items-center justify-center rounded ring-1 ${getWorkspaceColorMeta(column.workspace.color).pill}`}
            >
              {column.workspace.target.kind === "codex_cloud" ? (
                <Cloud className="h-2.5 w-2.5" />
              ) : column.workspace.target.kind === "ssh" ? (
                <Server className="h-2.5 w-2.5" />
              ) : (
                <FolderGit2 className="h-2.5 w-2.5" />
              )}
            </span>
          ) : columnAgent ? (
            <AgentAvatar agent={columnAgent} size="xs" />
          ) : column.assigneeType === "human" ? (
            <HumanAvatar size="xs" />
          ) : (
            <UserMinus className="h-3.5 w-3.5 shrink-0 text-zinc-500" />
          )}

          <span className="truncate text-xs font-semibold text-zinc-100">
            {column.title}
          </span>
          <span className="rounded-md bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400 ring-1 ring-zinc-800">
            {issues.length}
          </span>
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {handoffAgent && (
            <span
              className="inline-flex items-center gap-1 rounded-md bg-zinc-900/90 px-1.5 py-0.5 text-[10px] text-zinc-300 ring-1 ring-zinc-800"
              title={`工作流自动交接：拖入此列将指派给 ${handoffAgent.name}`}
            >
              <AgentAvatar agent={handoffAgent} size="xs" />
              <span className="max-w-[68px] truncate">{handoffAgent.name}</span>
            </span>
          )}
          {(column.status === "done" || column.status === "cancelled") &&
            issues.length > 0 &&
            onArchiveColumn && (
              <button
                type="button"
                onClick={() => onArchiveColumn(column.status!)}
                title={`一键归档 ${column.title} 列全部 ${issues.length} 个任务`}
                className="flex h-6 items-center gap-1 rounded-md px-1.5 text-[10px] font-medium text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100"
              >
                <Archive className="h-3 w-3" />
                <span>归档</span>
              </button>
            )}
          <button
            type="button"
            onClick={() => onCreateInColumn(column)}
            title={`在 ${column.title} 新建 Issue`}
            className="flex h-6 w-6 items-center justify-center rounded-md text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-100"
          >
            <Plus className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      {/* Droppable Cards Container */}
      <div
        ref={setNodeRef}
        className="relative flex min-h-0 flex-1 flex-col gap-2 overflow-y-auto px-2 pb-3"
      >
        <SortableContext
          items={issues.map((i) => i.id)}
          strategy={verticalListSortingStrategy}
        >
          {issues.length === 0 ? (
            <div
              className={`flex h-24 flex-col items-center justify-center rounded-xl border border-dashed text-center text-[11px] transition ${
                isOver
                  ? "border-sky-500/50 bg-sky-500/10 text-sky-300"
                  : "border-zinc-800/80 text-zinc-600"
              }`}
            >
              <span>{isOver ? "松手放置到此处" : "暂无任务"}</span>
              {column.status === "backlog" && !isOver && (
                <span className="mt-0.5 text-[10px] text-zinc-700">
                  停泊区不自动触发 Agent
                </span>
              )}
            </div>
          ) : (
            issues.map((issue) => (
              <DraggableBoardCard
                key={issue.id}
                issue={issue}
                workspace={
                  issue.workspaceId ? workspaceMap?.get(issue.workspaceId) : undefined
                }
                showWorkspaceBadge={showWorkspaceBadge && !column.workspaceId}
                agentMap={agentMap}
                activeRun={activeRunsByIssue.get(issue.id)}
                runCount={runCountByIssue.get(issue.id) ?? 0}
                selected={selectedIssueId === issue.id}
                displayPrefs={displayPrefs}
                nowTick={nowTick}
                onSelect={() => onSelectIssue(issue.id)}
                onDispatch={() => onDispatchIssue(issue)}
                onCancelRun={onCancelRun}
              />
            ))
          )}
        </SortableContext>

        {/* Drop handoff hint */}
        {isOver && handoffAgent && (
          <div className="pointer-events-none sticky bottom-1 flex items-center justify-center gap-1.5 rounded-lg border border-dashed border-sky-500/50 bg-zinc-950/95 px-2.5 py-2 text-[11px] text-sky-300 shadow-lg">
            <Sparkles className="h-3.5 w-3.5 shrink-0" />
            <span className="truncate">
              {autoDispatchOnMove
                ? `松手后交接给 ${handoffAgent.name} 并运行`
                : `松手后自动指派给 ${handoffAgent.name}`}
            </span>
          </div>
        )}
      </div>
    </div>
  );
});
