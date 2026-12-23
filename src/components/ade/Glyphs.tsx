import {
  AlertOctagon,
  Bot,
  CheckCircle2,
  Circle,
  CircleDashed,
  CircleDot,
  Clock,
  User,
  XCircle,
} from "lucide-react";
import type { AgentProfile, IssuePriority, IssueStatus } from "../../types";
import { AVATAR_COLOR_MAP, PRIORITY_META, STATUS_META } from "./config";

export function StatusIcon({
  status,
  className = "h-3.5 w-3.5",
}: {
  status: IssueStatus;
  className?: string;
}) {
  const color = STATUS_META[status].accentText;
  switch (status) {
    case "backlog":
      return <CircleDashed className={`${className} ${color}`} />;
    case "todo":
      return <Circle className={`${className} ${color}`} />;
    case "in_progress":
      return <Clock className={`${className} ${color}`} />;
    case "in_review":
      return <CircleDot className={`${className} ${color}`} />;
    case "blocked":
      return <AlertOctagon className={`${className} ${color}`} />;
    case "done":
      return <CheckCircle2 className={`${className} ${color}`} />;
    case "cancelled":
      return <XCircle className={`${className} ${color}`} />;
  }
}

export function PriorityIcon({
  priority,
  className = "h-3.5 w-3.5",
}: {
  priority: IssuePriority;
  className?: string;
}) {
  const meta = PRIORITY_META[priority];
  if (priority === "urgent") {
    return (
      <span
        className={`inline-flex items-center justify-center ${meta.color}`}
        title={meta.zhLabel}
      >
        <AlertOctagon className={className} />
      </span>
    );
  }
  if (priority === "none") {
    return (
      <span
        className={`inline-flex items-center gap-0.5 ${meta.color}`}
        title={meta.zhLabel}
      >
        <span className="h-0.5 w-1 rounded-full bg-current" />
        <span className="h-0.5 w-1 rounded-full bg-current" />
      </span>
    );
  }
  const bars = meta.bars; // 1..3
  return (
    <span
      className={`inline-flex h-3.5 w-3.5 items-end justify-center gap-[1.5px] pb-[1px] ${meta.color}`}
      title={meta.zhLabel}
    >
      <span
        className={`w-[2.5px] rounded-[1px] ${bars >= 1 ? "bg-current" : "bg-zinc-700"}`}
        style={{ height: "4px" }}
      />
      <span
        className={`w-[2.5px] rounded-[1px] ${bars >= 2 ? "bg-current" : "bg-zinc-700"}`}
        style={{ height: "7px" }}
      />
      <span
        className={`w-[2.5px] rounded-[1px] ${bars >= 3 ? "bg-current" : "bg-zinc-700"}`}
        style={{ height: "10px" }}
      />
    </span>
  );
}

export function AgentAvatar({
  agent,
  size = "sm",
  working = false,
}: {
  agent: Pick<AgentProfile, "name" | "avatarColor">;
  size?: "xs" | "sm" | "md";
  working?: boolean;
}) {
  const palette = AVATAR_COLOR_MAP[agent.avatarColor] ?? AVATAR_COLOR_MAP.sky;
  const dims =
    size === "xs"
      ? "h-4.5 w-4.5 text-[9px]"
      : size === "md"
        ? "h-8 w-8 text-xs"
        : "h-5.5 w-5.5 text-[10px]";

  const iconDims =
    size === "xs" ? "h-2.5 w-2.5" : size === "md" ? "h-4 w-4" : "h-3 w-3";

  return (
    <span className="relative inline-flex shrink-0">
      <span
        className={`inline-flex items-center justify-center rounded-md font-semibold ring-1 ${dims} ${palette.bg} ${palette.text} ${palette.ring}`}
        title={agent.name}
      >
        <Bot className={iconDims} />
      </span>
      {working && (
        <span className="absolute -right-0.5 -bottom-0.5 flex h-2 w-2">
          <span className="absolute inline-flex h-full w-full animate-ping rounded-full bg-sky-400 opacity-75" />
          <span className="relative inline-flex h-2 w-2 rounded-full bg-sky-400" />
        </span>
      )}
    </span>
  );
}

export function HumanAvatar({ size = "sm" }: { size?: "xs" | "sm" | "md" }) {
  const dims =
    size === "xs" ? "h-4.5 w-4.5" : size === "md" ? "h-8 w-8" : "h-5.5 w-5.5";
  const iconDims =
    size === "xs" ? "h-2.5 w-2.5" : size === "md" ? "h-4 w-4" : "h-3 w-3";
  return (
    <span
      className={`inline-flex shrink-0 items-center justify-center rounded-md bg-zinc-800 text-zinc-300 ring-1 ring-zinc-700 ${dims}`}
      title="Developer"
    >
      <User className={iconDims} />
    </span>
  );
}
