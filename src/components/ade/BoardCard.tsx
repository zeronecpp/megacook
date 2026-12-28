import { memo } from "react";
import { useSortable } from "@dnd-kit/sortable";
import { CSS } from "@dnd-kit/utilities";
import {
  Clock,
  Cloud,
  Loader2,
  MessageSquare,
  Play,
  Server,
  ShieldCheck,
  Square,
} from "lucide-react";
import type { AgentProfile, AgentRun, Issue, WorkspaceEntry } from "../../types";
import {
  formatCountdownMs,
  formatRelativeTime,
  labelChipStyle,
} from "./config";
import { AgentAvatar, HumanAvatar, PriorityIcon } from "./Glyphs";
import { getWorkspaceColorMeta } from "../workspaceMeta";

export interface CardDisplayPrefs {
  priority: boolean;
  workspace: boolean;
  description: boolean;
  labels: boolean;
  assignee: boolean;
  updatedAt: boolean;
}

export const DEFAULT_CARD_DISPLAY: CardDisplayPrefs = {
  priority: true,
  workspace: true,
  description: false,
  labels: true,
  assignee: true,
  updatedAt: true,
};

interface BoardCardContentProps {
  issue: Issue;
  workspace?: WorkspaceEntry;
  showWorkspaceBadge?: boolean;
  agentMap: Map<string, AgentProfile>;
  activeRun?: AgentRun;
  runCount: number;
  selected?: boolean;
  displayPrefs: CardDisplayPrefs;
  nowTick?: number;
  onSelect?: () => void;
  onDispatch?: () => void;
  onCancelRun?: (runId: string) => void;
}

export const BoardCardContent = memo(function BoardCardContent({
  issue,
  workspace,
  showWorkspaceBadge = true,
  agentMap,
  activeRun,
  runCount,
  selected = false,
  displayPrefs,
  nowTick,
  onSelect,
  onDispatch,
  onCancelRun,
}: BoardCardContentProps) {
  const assignedAgent =
    issue.assigneeType === "agent" && issue.assigneeId
      ? agentMap.get(issue.assigneeId)
      : undefined;
  const supervisorAgent = issue.supervisorAgentId
    ? agentMap.get(issue.supervisorAgentId)
    : undefined;

  const workingAgent = activeRun ? agentMap.get(activeRun.agentId) : undefined;
  const isWaitingQuota = activeRun?.status === "waiting_quota";
  const isWorking = Boolean(activeRun) && !isWaitingQuota;

  return (
    <div
      data-issue-card="true"
      onClick={onSelect}
      className={`group relative cursor-pointer rounded-xl border p-3 transition select-none ${
        selected
          ? "border-sky-500/60 bg-zinc-900 shadow-[0_0_0_1px_rgba(56,189,248,0.25)]"
          : isWaitingQuota
            ? "border-amber-500/45 bg-zinc-900/95 hover:border-amber-400/70"
            : isWorking
              ? "border-sky-500/40 bg-zinc-900/95 hover:border-sky-400/60"
              : "border-zinc-800/90 bg-zinc-900/75 hover:border-zinc-700 hover:bg-zinc-900"
      }`}
    >
      {/* Row 1: Priority + Identifier + Project Badge (left), Live Working / Quick Action (right) */}
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          {displayPrefs.priority && <PriorityIcon priority={issue.priority} />}
          <span className="shrink-0 font-mono text-[11px] font-medium text-zinc-400">
            {issue.identifier}
          </span>
          {displayPrefs.workspace && showWorkspaceBadge && workspace && (
            <span
              className={`inline-flex max-w-[116px] items-center gap-1 truncate rounded-md px-1.5 py-0.5 text-[10px] font-medium ring-1 ${getWorkspaceColorMeta(workspace.color).pill}`}
              title={`归属项目: ${workspace.name}`}
            >
              {workspace.target.kind === "codex_cloud" ? (
                <Cloud className="h-2.5 w-2.5 shrink-0" />
              ) : workspace.target.kind === "ssh" ? (
                <Server className="h-2.5 w-2.5 shrink-0" />
              ) : (
                <span
                  className={`h-1.5 w-1.5 shrink-0 rounded-full ${getWorkspaceColorMeta(workspace.color).dot}`}
                />
              )}
              <span className="truncate">{workspace.name}</span>
            </span>
          )}
        </div>

        <div className="flex items-center gap-1">
          {isWaitingQuota && activeRun ? (
            <button
              type="button"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onCancelRun?.(activeRun.runId);
              }}
              title={
                activeRun.quotaWait
                  ? `额度冷却中：${activeRun.quotaWait.reason}（点击取消等待）`
                  : "额度冷却中（点击取消等待）"
              }
              className="flex items-center gap-1 rounded-md bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/40 transition hover:bg-rose-500/20 hover:text-rose-300 hover:ring-rose-500/40"
            >
              <Clock className="h-2.5 w-2.5 shrink-0 group-hover:hidden" />
              <Square className="hidden h-2.5 w-2.5 fill-current group-hover:block" />
              <span className="max-w-[104px] truncate font-mono text-[9.5px] group-hover:hidden">
                {activeRun.quotaWait
                  ? `额度冷却 ${formatCountdownMs(activeRun.quotaWait.resumeAtMs, nowTick ?? Date.now())}`
                  : "额度冷却"}
              </span>
              <span className="hidden group-hover:inline">取消</span>
            </button>
          ) : isWorking && activeRun ? (
            <button
              type="button"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onCancelRun?.(activeRun.runId);
              }}
              title={`停止 ${workingAgent?.name ?? activeRun.agentName}`}
              className="flex items-center gap-1 rounded-md bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-rose-500/20 hover:text-rose-300 hover:ring-rose-500/40"
            >
              <Loader2 className="h-2.5 w-2.5 animate-spin group-hover:hidden" />
              <Square className="hidden h-2.5 w-2.5 fill-current group-hover:block" />
              <span className="ade-shimmer-text max-w-[84px] truncate font-medium group-hover:hidden">
                {workingAgent?.name ?? activeRun.agentName}
              </span>
              <span className="hidden group-hover:inline">停止</span>
            </button>
          ) : assignedAgent && onDispatch ? (
            <button
              type="button"
              onPointerDown={(e) => e.stopPropagation()}
              onClick={(e) => {
                e.stopPropagation();
                onDispatch();
              }}
              title={`派发给 ${assignedAgent.name} 执行`}
              className="flex items-center gap-1 rounded-md bg-zinc-800/90 px-1.5 py-0.5 text-[10px] font-medium text-zinc-300 opacity-0 ring-1 ring-zinc-700/80 transition group-hover:opacity-100 hover:bg-sky-500/20 hover:text-sky-200 hover:ring-sky-500/40"
            >
              <Play className="h-2.5 w-2.5 fill-current" />
              <span>运行</span>
            </button>
          ) : null}
        </div>
      </div>

      {/* Row 2: Title */}
      <h4 className="mt-1.5 line-clamp-2 text-[13px] leading-snug font-medium text-zinc-100">
        {issue.title}
      </h4>

      {/* Optional description preview */}
      {displayPrefs.description && issue.description.trim() && (
        <p className="mt-1 line-clamp-2 text-[11px] leading-relaxed text-zinc-400">
          {issue.description}
        </p>
      )}

      {/* Chip row: Labels + optional Supervisor Agent */}
      {((displayPrefs.labels && issue.labels.length > 0) ||
        supervisorAgent) && (
        <div className="mt-2.5 flex flex-wrap items-center gap-1">
          {displayPrefs.labels &&
            issue.labels.slice(0, 3).map((label) => (
              <span
                key={label}
                className={`rounded-md px-1.5 py-0.5 text-[10px] font-medium ${labelChipStyle(label)}`}
              >
                {label}
              </span>
            ))}
          {displayPrefs.labels && issue.labels.length > 3 && (
            <span className="rounded-md bg-zinc-800 px-1.5 py-0.5 text-[10px] text-zinc-400">
              +{issue.labels.length - 3}
            </span>
          )}
          {supervisorAgent && (
            <span
              className="inline-flex items-center gap-1 rounded-md bg-violet-500/12 px-1.5 py-0.5 text-[10px] font-medium text-violet-300 ring-1 ring-violet-500/30"
              title={`Agent 监控验收: ${supervisorAgent.name}`}
            >
              <ShieldCheck className="h-2.5 w-2.5 shrink-0" />
              <span className="max-w-[84px] truncate">
                {supervisorAgent.name}
              </span>
            </span>
          )}
        </div>
      )}

      {/* Meta footer row */}
      <div className="mt-2.5 flex items-center justify-between gap-2 pt-1 text-[11px] text-zinc-500">
        <div className="flex min-w-0 items-center gap-1.5">
          {displayPrefs.assignee && (
            <>
              {assignedAgent ? (
                <div className="flex min-w-0 items-center gap-1.5">
                  <AgentAvatar
                    agent={assignedAgent}
                    size="xs"
                    working={isWorking}
                  />
                  <span className="truncate text-[11px] text-zinc-300">
                    {assignedAgent.name}
                  </span>
                </div>
              ) : issue.assigneeType === "human" ? (
                <div className="flex items-center gap-1.5">
                  <HumanAvatar size="xs" />
                  <span className="text-[11px] text-zinc-300">Developer</span>
                </div>
              ) : (
                <span className="text-[11px] text-zinc-600">未指派</span>
              )}
            </>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-2 text-[10px] text-zinc-500">
          {issue.comments.length > 0 && (
            <span className="inline-flex items-center gap-0.5">
              <MessageSquare className="h-2.5 w-2.5" />
              {issue.comments.length}
            </span>
          )}
          {runCount > 0 && (
            <span
              className="rounded bg-zinc-800/90 px-1 py-0.5 font-mono text-[9px] text-zinc-400"
              title={`已执行 ${runCount} 次 Agent 运行`}
            >
              {runCount} run{runCount > 1 ? "s" : ""}
            </span>
          )}
          {displayPrefs.updatedAt && (
            <span>{formatRelativeTime(issue.updatedAtMs)}</span>
          )}
        </div>
      </div>
    </div>
  );
});

export const DraggableBoardCard = memo(function DraggableBoardCard(
  props: BoardCardContentProps,
) {
  const {
    attributes,
    listeners,
    setNodeRef,
    transform,
    transition,
    isDragging,
  } = useSortable({
    id: props.issue.id,
    data: { issue: props.issue },
  });

  const style = {
    transform: CSS.Transform.toString(transform),
    transition,
  };

  return (
    <div
      ref={setNodeRef}
      style={style}
      {...attributes}
      {...listeners}
      onKeyDown={(e) => {
        if ((e.key === " " || e.key === "Enter") && e.target === e.currentTarget) {
          e.preventDefault();
          props.onSelect?.();
        }
      }}
      className={isDragging ? "opacity-35" : undefined}
    >
      <BoardCardContent {...props} />
    </div>
  );
});
