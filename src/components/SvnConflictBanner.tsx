import { useState } from "react";
import {
  AlertTriangle,
  Check,
  ChevronDown,
  ChevronUp,
  Copy,
  FolderOpen,
  RefreshCw,
  X,
} from "lucide-react";
import type { SvnConflictEntry } from "../types";

interface SvnConflictBannerProps {
  projectRoot: string;
  conflicts: SvnConflictEntry[];
  refreshing: boolean;
  onRefresh: () => void;
  onOpenPath: (fullPath: string) => void;
  onDismiss: () => void;
}

const DEFAULT_VISIBLE_COUNT = 3;

function kindBadge(kind: string) {
  switch (kind) {
    case "tree":
      return {
        label: "树冲突",
        cls: "bg-amber-500/20 text-amber-200 ring-amber-500/35",
      };
    case "property":
      return {
        label: "属性冲突",
        cls: "bg-violet-500/20 text-violet-200 ring-violet-500/35",
      };
    case "mixed":
      return {
        label: "复合冲突",
        cls: "bg-rose-500/25 text-rose-200 ring-rose-500/45",
      };
    default:
      return {
        label: "内容冲突",
        cls: "bg-rose-500/20 text-rose-200 ring-rose-500/40",
      };
  }
}

function joinWinPath(root: string, rel: string): string {
  const cleanRoot = root.replace(/[\\/]+$/, "");
  const cleanRel = rel.replace(/^[\\/]+/, "").replace(/\//g, "\\");
  return `${cleanRoot}\\${cleanRel}`;
}

export function SvnConflictBanner({
  projectRoot,
  conflicts,
  refreshing,
  onRefresh,
  onOpenPath,
  onDismiss,
}: SvnConflictBannerProps) {
  const [expanded, setExpanded] = useState(false);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);

  if (conflicts.length === 0) return null;

  const hasMore = conflicts.length > DEFAULT_VISIBLE_COUNT;
  const shown = expanded ? conflicts : conflicts.slice(0, DEFAULT_VISIBLE_COUNT);

  const handleCopy = async (path: string) => {
    try {
      await navigator.clipboard.writeText(joinWinPath(projectRoot, path));
      setCopiedPath(path);
      setTimeout(() => {
        setCopiedPath((prev) => (prev === path ? null : prev));
      }, 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <div className="border-b border-rose-500/35 bg-rose-950/40 px-4 py-2.5 text-xs text-rose-100">
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-2">
          <AlertTriangle className="h-4 w-4 shrink-0 text-rose-400" />
          <span className="font-semibold text-rose-200">
            检测到 {conflicts.length} 个 SVN 冲突
          </span>
          <span className="hidden text-[11px] text-rose-300/80 sm:inline">
            请先通过 SVN 客户端或命令行 `svn resolve` 解决，再继续同步或提交
          </span>
        </div>

        <div className="flex items-center gap-1.5">
          {hasMore && (
            <button
              onClick={() => setExpanded((v) => !v)}
              className="flex items-center gap-1 rounded-md bg-rose-500/15 px-2 py-1 text-[11px] font-medium text-rose-200 ring-1 ring-rose-500/30 transition hover:bg-rose-500/25"
            >
              {expanded ? (
                <>
                  <ChevronUp className="h-3 w-3" />
                  收起
                </>
              ) : (
                <>
                  <ChevronDown className="h-3 w-3" />
                  展开全部 ({conflicts.length})
                </>
              )}
            </button>
          )}

          <button
            onClick={onRefresh}
            disabled={refreshing}
            className="flex items-center gap-1 rounded-md bg-rose-500/15 px-2 py-1 text-[11px] font-medium text-rose-200 ring-1 ring-rose-500/30 transition hover:bg-rose-500/25 disabled:opacity-50"
            title="重新检查 SVN 冲突状态"
          >
            <RefreshCw className={`h-3 w-3 ${refreshing ? "animate-spin" : ""}`} />
            重新检测
          </button>

          <button
            onClick={onDismiss}
            className="rounded-md p-1 text-rose-300/80 transition hover:bg-rose-500/20 hover:text-rose-100"
            title="暂时收起（可在顶部栏随时重新展开）"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      </div>

      <ul className="mt-2 max-h-40 space-y-1 overflow-y-auto pr-1">
        {shown.map((item) => {
          const badge = kindBadge(item.kind);
          const fullPath = joinWinPath(projectRoot, item.path);
          const isCopied = copiedPath === item.path;
          return (
            <li
              key={`${item.kind}:${item.path}`}
              className="flex items-center justify-between gap-2 rounded-md bg-zinc-950/60 px-2.5 py-1.5 ring-1 ring-rose-500/20"
            >
              <div className="flex min-w-0 flex-1 flex-wrap items-center gap-2">
                <span
                  className={`shrink-0 rounded px-1.5 py-0.5 text-[10px] font-medium ring-1 ${badge.cls}`}
                >
                  {badge.label}
                </span>
                <span
                  className="truncate font-mono text-[11px] text-rose-100"
                  title={fullPath}
                >
                  {item.path}
                </span>
                {item.detail && (
                  <span className="truncate text-[11px] text-rose-300/75">
                    ({item.detail})
                  </span>
                )}
              </div>

              <div className="flex shrink-0 items-center gap-1">
                <button
                  onClick={() => onOpenPath(fullPath)}
                  className="flex items-center gap-1 rounded bg-zinc-800/90 px-2 py-0.5 text-[11px] text-zinc-200 transition hover:bg-zinc-700 hover:text-white"
                  title={`在资源管理器中定位 ${fullPath}`}
                >
                  <FolderOpen className="h-3 w-3" />
                  定位
                </button>
                <button
                  onClick={() => void handleCopy(item.path)}
                  className="flex items-center gap-1 rounded bg-zinc-800/90 px-1.5 py-0.5 text-[11px] text-zinc-300 transition hover:bg-zinc-700 hover:text-white"
                  title="复制完整路径"
                >
                  {isCopied ? (
                    <Check className="h-3 w-3 text-emerald-400" />
                  ) : (
                    <Copy className="h-3 w-3" />
                  )}
                </button>
              </div>
            </li>
          );
        })}
      </ul>
    </div>
  );
}
