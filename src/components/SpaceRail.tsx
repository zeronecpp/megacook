import { showDocument } from "../api/tauri";
import { BookOpen, Bot, KanbanSquare, Settings, TerminalSquare } from "lucide-react";
import type { AppSpace } from "../types";

interface SpaceRailProps {
  activeSpace: AppSpace;
  onSelectSpace: (space: AppSpace) => void;
  activeAgentRunCount: number;
  activeTaskRunCount: number;
  onlineRuntimeCount: number;
  onOpenSettings: () => void;
}

export function SpaceRail({
  activeSpace,
  onSelectSpace,
  activeAgentRunCount,
  activeTaskRunCount,
  onlineRuntimeCount,
  onOpenSettings,
}: SpaceRailProps) {
  const navItems: Array<{
    key: AppSpace;
    label: string;
    icon: typeof KanbanSquare;
    badge?: number;
    badgePulse?: boolean;
    dot?: boolean;
  }> = [
    {
      key: "board",
      label: "看板",
      icon: KanbanSquare,
      badge: activeAgentRunCount > 0 ? activeAgentRunCount : undefined,
      badgePulse: activeAgentRunCount > 0,
    },
    {
      key: "agents",
      label: "Agents",
      icon: Bot,
      dot: onlineRuntimeCount > 0,
    },
    {
      key: "workbench",
      label: "工程台",
      icon: TerminalSquare,
      badge: activeTaskRunCount > 0 ? activeTaskRunCount : undefined,
      badgePulse: activeTaskRunCount > 0,
    },
  ];

  return (
    <nav
      aria-label="ADE 空间导航"
      className="flex w-16 shrink-0 flex-col items-center justify-between border-r border-zinc-800/90 bg-zinc-950 py-3"
    >
      <div className="flex flex-col items-center gap-2">
        {navItems.map(({ key, label, icon: Icon, badge, badgePulse, dot }) => {
          const active = activeSpace === key;
          return (
            <button
              key={key}
              onClick={() => onSelectSpace(key)}
              title={label}
              className={`group relative flex w-12 flex-col items-center gap-1 rounded-xl px-1 py-2 text-[10px] font-medium transition ${
                active
                  ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                  : "text-zinc-500 hover:bg-zinc-900 hover:text-zinc-200"
              }`}
            >
              <div className="relative">
                <Icon className="h-4.5 w-4.5" />
                {badge !== undefined && (
                  <span
                    className={`absolute -top-1.5 -right-2 flex h-4 min-w-4 items-center justify-center rounded-full px-1 text-[9px] font-bold ${
                      badgePulse
                        ? "bg-sky-500 text-zinc-950"
                        : "bg-zinc-700 text-zinc-100"
                    }`}
                  >
                    {badge}
                  </span>
                )}
                {dot && badge === undefined && (
                  <span className="absolute -top-0.5 -right-1 h-2 w-2 rounded-full bg-emerald-400 ring-2 ring-zinc-950" />
                )}
              </div>
              <span>{label}</span>
            </button>
          );
        })}
        <button
          type="button"
          title="打开 Markdown 文件"
          onClick={() => showDocument(null)}
          className="flex w-12 flex-col items-center gap-1 rounded-xl py-2 text-[10px] font-medium text-zinc-500 transition hover:bg-zinc-900 hover:text-zinc-200"
        >
          <BookOpen className="h-4.5 w-4.5" />
          阅读器
        </button>
      </div>

      <button
        onClick={onOpenSettings}
        title="工作区与引擎设置"
        className="flex h-10 w-10 items-center justify-center rounded-xl text-zinc-500 transition hover:bg-zinc-900 hover:text-zinc-200"
      >
        <Settings className="h-4.5 w-4.5" />
      </button>
    </nav>
  );
}
