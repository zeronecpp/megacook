import type {
  AgentProvider,
  IssuePriority,
  IssueStatus,
  IssueStatusCategory,
} from "../../types";

// Built-in issue status ordering & category mapping
export const BUILT_IN_STATUS_ORDER: IssueStatus[] = [
  "backlog",
  "todo",
  "in_progress",
  "in_review",
  "blocked",
  "done",
  "cancelled",
];

export const DEFAULT_VISIBLE_STATUSES: IssueStatus[] = [
  "backlog",
  "todo",
  "in_progress",
  "in_review",
  "blocked",
  "done",
];

export const STATUS_META: Record<
  IssueStatus,
  {
    label: string;
    zhLabel: string;
    category: IssueStatusCategory;
    accentText: string;
    accentDot: string;
    badgeBg: string;
    columnTint: string;
    description: string;
  }
> = {
  backlog: {
    label: "Backlog",
    zhLabel: "需求池",
    category: "unstarted",
    accentText: "text-zinc-400",
    accentDot: "bg-zinc-500",
    badgeBg: "bg-zinc-800/80 text-zinc-300",
    columnTint: "border-zinc-800/80",
    description: "停泊区：指派 Agent 不会自动触发，移至 Todo / In Progress 后激活",
  },
  todo: {
    label: "Todo",
    zhLabel: "待办",
    category: "unstarted",
    accentText: "text-zinc-200",
    accentDot: "bg-zinc-300",
    badgeBg: "bg-zinc-800 text-zinc-200",
    columnTint: "border-zinc-800/90",
    description: "已就绪的工作项，可随时派发 Agent 执行",
  },
  in_progress: {
    label: "In Progress",
    zhLabel: "进行中",
    category: "started",
    accentText: "text-amber-300",
    accentDot: "bg-amber-400",
    badgeBg: "bg-amber-500/15 text-amber-300",
    columnTint: "border-amber-500/25",
    description: "Agent 或开发者正在处理中的任务",
  },
  in_review: {
    label: "In Review",
    zhLabel: "待评审",
    category: "started",
    accentText: "text-sky-300",
    accentDot: "bg-sky-400",
    badgeBg: "bg-sky-500/15 text-sky-300",
    columnTint: "border-sky-500/25",
    description: "Agent 完成交付后自动流转至此，等待人工 Review 或二次验证",
  },
  blocked: {
    label: "Blocked",
    zhLabel: "阻塞",
    category: "started",
    accentText: "text-rose-300",
    accentDot: "bg-rose-400",
    badgeBg: "bg-rose-500/15 text-rose-300",
    columnTint: "border-rose-500/25",
    description: "存在外部依赖、冲突或需要人工介入决策",
  },
  done: {
    label: "Done",
    zhLabel: "已完成",
    category: "done",
    accentText: "text-emerald-300",
    accentDot: "bg-emerald-400",
    badgeBg: "bg-emerald-500/15 text-emerald-300",
    columnTint: "border-emerald-500/25",
    description: "已通过验证并合并/交付的任务",
  },
  cancelled: {
    label: "Cancelled",
    zhLabel: "已取消",
    category: "closed",
    accentText: "text-zinc-500",
    accentDot: "bg-zinc-600",
    badgeBg: "bg-zinc-800/60 text-zinc-500",
    columnTint: "border-zinc-800/60",
    description: "放弃或重复的任务",
  },
};

// Built-in priority ordering & visual metadata
export const PRIORITY_ORDER: IssuePriority[] = [
  "urgent",
  "high",
  "medium",
  "low",
  "none",
];

export const PRIORITY_META: Record<
  IssuePriority,
  {
    label: string;
    zhLabel: string;
    bars: number;
    color: string;
    badgeBg: string;
  }
> = {
  urgent: {
    label: "Urgent",
    zhLabel: "紧急",
    bars: 4,
    color: "text-rose-400",
    badgeBg: "bg-rose-500/15 text-rose-300 ring-1 ring-rose-500/30",
  },
  high: {
    label: "High",
    zhLabel: "高",
    bars: 3,
    color: "text-amber-400",
    badgeBg: "bg-amber-500/15 text-amber-300 ring-1 ring-amber-500/30",
  },
  medium: {
    label: "Medium",
    zhLabel: "中",
    bars: 2,
    color: "text-sky-400",
    badgeBg: "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/30",
  },
  low: {
    label: "Low",
    zhLabel: "低",
    bars: 1,
    color: "text-zinc-400",
    badgeBg: "bg-zinc-800 text-zinc-300 ring-1 ring-zinc-700",
  },
  none: {
    label: "No priority",
    zhLabel: "无优先级",
    bars: 0,
    color: "text-zinc-600",
    badgeBg: "bg-zinc-900 text-zinc-500 ring-1 ring-zinc-800",
  },
};

export const PROVIDER_META: Record<
  AgentProvider,
  { label: string; short: string; commandHint: string; badgeClass: string }
> = {
  cursor: {
    label: "Cursor Agent",
    short: "Cursor",
    commandHint: "cursor-agent --print --force --trust --output-format stream-json",
    badgeClass: "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/30",
  },
  codex: {
    label: "Codex",
    short: "Codex",
    commandHint: "codex app-server --stdio（自动识别 Codex App / CLI）",
    badgeClass: "bg-indigo-500/15 text-indigo-300 ring-1 ring-indigo-500/30",
  },
  antigravity: {
    label: "Antigravity",
    short: "Antigravity",
    commandHint: "agy acp / agy -p --output-format stream-json --dangerously-skip-permissions",
    badgeClass: "bg-violet-500/15 text-violet-300 ring-1 ring-violet-500/30",
  },
  gemini: {
    label: "Gemini CLI",
    short: "Gemini",
    commandHint: "gemini --approval-mode yolo -o stream-json -p <stdin>",
    badgeClass: "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30",
  },
  codebuddy: {
    label: "CodeBuddy",
    short: "CodeBuddy",
    commandHint: "codebuddy -p --output-format stream-json --dangerously-skip-permissions",
    badgeClass: "bg-cyan-500/15 text-cyan-300 ring-1 ring-cyan-500/30",
  },
  claude: {
    label: "Claude Code",
    short: "Claude",
    commandHint: "claude -p --output-format stream-json --dangerously-skip-permissions",
    badgeClass: "bg-amber-500/15 text-amber-300 ring-1 ring-amber-500/30",
  },
  opencode: {
    label: "OpenCode",
    short: "OpenCode",
    commandHint: "opencode run",
    badgeClass: "bg-teal-500/15 text-teal-300 ring-1 ring-teal-500/30",
  },
  custom: {
    label: "Custom CLI",
    short: "Custom",
    commandHint: "自定义命令行（从 stdin 接收 Prompt）",
    badgeClass: "bg-zinc-800 text-zinc-300 ring-1 ring-zinc-700",
  },
};

export const AVATAR_COLOR_MAP: Record<
  string,
  { bg: string; text: string; ring: string }
> = {
  sky: {
    bg: "bg-sky-500/20",
    text: "text-sky-300",
    ring: "ring-sky-400/40",
  },
  violet: {
    bg: "bg-violet-500/20",
    text: "text-violet-300",
    ring: "ring-violet-400/40",
  },
  emerald: {
    bg: "bg-emerald-500/20",
    text: "text-emerald-300",
    ring: "ring-emerald-400/40",
  },
  amber: {
    bg: "bg-amber-500/20",
    text: "text-amber-300",
    ring: "ring-amber-400/40",
  },
  rose: {
    bg: "bg-rose-500/20",
    text: "text-rose-300",
    ring: "ring-rose-400/40",
  },
  cyan: {
    bg: "bg-cyan-500/20",
    text: "text-cyan-300",
    ring: "ring-cyan-400/40",
  },
};

export const PRESET_LABELS = [
  "Feature",
  "Bug",
  "Refactor",
  "TypeScript",
  "Backend",
  "UI",
  "Config",
  "Review",
];

export function formatRelativeTime(timestampMs: number): string {
  const diffSec = Math.max(0, Math.floor((Date.now() - timestampMs) / 1000));
  if (diffSec < 45) return "刚刚";
  const diffMin = Math.floor(diffSec / 60);
  if (diffMin < 60) return `${diffMin} 分钟前`;
  const diffHour = Math.floor(diffMin / 60);
  if (diffHour < 24) return `${diffHour} 小时前`;
  const diffDay = Math.floor(diffHour / 24);
  if (diffDay < 30) return `${diffDay} 天前`;
  return new Date(timestampMs).toLocaleDateString("zh-CN");
}

export function formatDurationMs(startedAtMs: number, endedAtMs: number | null): string {
  const ms = Math.max(0, (endedAtMs ?? Date.now()) - startedAtMs);
  const totalSec = Math.floor(ms / 1000);
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  return `${String(min).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
}

export function formatCountdownMs(targetMs: number, nowMs: number): string {
  const diff = targetMs - nowMs;
  if (diff <= 0) return "即将续跑";
  const totalSec = Math.ceil(diff / 1000);
  const h = Math.floor(totalSec / 3600);
  const m = Math.floor((totalSec % 3600) / 60);
  const s = totalSec % 60;
  if (h > 0) {
    return `${h}h ${String(m).padStart(2, "0")}m ${String(s).padStart(2, "0")}s`;
  }
  if (m > 0) {
    return `${m}m ${String(s).padStart(2, "0")}s`;
  }
  return `${s}s`;
}

export function formatClockTime(epochMs: number): string {
  const d = new Date(epochMs);
  return `${String(d.getHours()).padStart(2, "0")}:${String(d.getMinutes()).padStart(2, "0")}:${String(d.getSeconds()).padStart(2, "0")}`;
}

export function labelChipStyle(label: string): string {
  const key = label.toLowerCase();
  if (key.includes("bug") || key.includes("urgent")) {
    return "bg-rose-500/12 text-rose-300 ring-1 ring-rose-500/25";
  }
  if (key.includes("ts") || key.includes("typescript") || key.includes("ui")) {
    return "bg-sky-500/12 text-sky-300 ring-1 ring-sky-500/25";
  }
  if (key.includes("ai") || key.includes("ade")) {
    return "bg-violet-500/12 text-violet-300 ring-1 ring-violet-500/25";
  }
  if (key.includes("review") || key.includes("config")) {
    return "bg-emerald-500/12 text-emerald-300 ring-1 ring-emerald-500/25";
  }
  if (key.includes("ue") || key.includes("c++") || key.includes("gameplay")) {
    return "bg-amber-500/12 text-amber-300 ring-1 ring-amber-500/25";
  }
  return "bg-zinc-800/90 text-zinc-300 ring-1 ring-zinc-700/80";
}
