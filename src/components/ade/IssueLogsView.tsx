import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowDown,
  Check,
  CheckCircle2,
  Clock,
  Cloud,
  Copy,
  Loader2,
  Search,
  ShieldCheck,
  Terminal,
  X,
  XCircle,
  Zap,
} from "lucide-react";
import type { AgentRun, LogLine } from "../../types";
import { formatDurationMs, formatRelativeTime } from "./config";

export type LogFilterKind = "all" | "tools" | "errors" | "stdout";

export function isToolLogLine(line: LogLine): boolean {
  if (line.stream !== "system") return false;
  const t = line.text.trimStart();
  return (
    t.startsWith("⚙") ||
    t.startsWith("✎") ||
    t.startsWith("$ ") ||
    t.startsWith("🛡") ||
    t.startsWith("⚡")
  );
}

export function isErrorLogLine(line: LogLine): boolean {
  if (line.stream === "stderr") return true;
  const t = line.text;
  return t.startsWith("✗") || t.includes("Error:") || t.includes("拦截");
}

export function filterRunLogs(
  logs: LogLine[],
  kind: LogFilterKind,
  query: string,
): LogLine[] {
  const q = query.trim().toLowerCase();
  return logs.filter((line) => {
    if (kind === "tools" && !isToolLogLine(line)) return false;
    if (kind === "errors" && !isErrorLogLine(line)) return false;
    if (kind === "stdout" && line.stream !== "stdout") return false;
    if (q && !line.text.toLowerCase().includes(q)) return false;
    return true;
  });
}

interface IssueLogsViewProps {
  runs: AgentRun[];
  selectedRunId: string | null;
  onSelectRunId: (runId: string) => void;
  nowTick: number;
}

export function IssueLogsView({
  runs,
  selectedRunId,
  onSelectRunId,
  nowTick,
}: IssueLogsViewProps) {
  const [filterKind, setFilterKind] = useState<LogFilterKind>("all");
  const [query, setQuery] = useState("");
  const [copied, setCopied] = useState(false);
  const [pinnedToBottom, setPinnedToBottom] = useState(true);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const selectedRun = useMemo(
    () => runs.find((r) => r.runId === selectedRunId) ?? runs[0] ?? null,
    [runs, selectedRunId],
  );

  // Reset scroll pin when switching runs
  useEffect(() => {
    setPinnedToBottom(true);
  }, [selectedRun?.runId]);

  const counts = useMemo(() => {
    if (!selectedRun) return { all: 0, tools: 0, errors: 0, stdout: 0 };
    let tools = 0;
    let errors = 0;
    let stdout = 0;
    for (const l of selectedRun.logs) {
      if (isToolLogLine(l)) tools++;
      if (isErrorLogLine(l)) errors++;
      if (l.stream === "stdout") stdout++;
    }
    return {
      all: selectedRun.logs.length,
      tools,
      errors,
      stdout,
    };
  }, [selectedRun]);

  const filteredLogs = useMemo(
    () =>
      selectedRun ? filterRunLogs(selectedRun.logs, filterKind, query) : [],
    [selectedRun, filterKind, query],
  );

  // Smart auto-scroll: only follow bottom when user hasn't scrolled up
  useEffect(() => {
    if (!pinnedToBottom || !scrollRef.current) return;
    scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
  }, [filteredLogs.length, selectedRun?.runId, pinnedToBottom]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
    setPinnedToBottom(distance <= 48);
  };

  const jumpToBottom = () => {
    if (!scrollRef.current) return;
    scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
    setPinnedToBottom(true);
  };

  const handleCopy = () => {
    if (!selectedRun) return;
    const text = filteredLogs.map((l) => l.text).join("\n");
    void navigator.clipboard.writeText(text).then(() => {
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1500);
    });
  };

  if (runs.length === 0) {
    return (
      <div className="flex flex-1 items-center justify-center p-6 text-xs text-zinc-500">
        尚无 Agent 运行日志。点击派发或发送追问即可启动执行。
      </div>
    );
  }

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* All-Runs Selector Strip (No 8-run truncation!) */}
      <div className="flex items-center gap-1.5 overflow-x-auto border-b border-zinc-800/80 bg-zinc-950/90 px-3 py-2">
        {runs.map((run, idx) => {
          const active = run.runId === selectedRun?.runId;
          const runNum = runs.length - idx;
          const errCount = run.logs.filter((l) => l.stream === "stderr").length;
          return (
            <button
              key={run.runId}
              type="button"
              onClick={() => onSelectRunId(run.runId)}
              className={`inline-flex shrink-0 items-center gap-1.5 rounded-lg border px-2.5 py-1 text-[11px] transition ${
                active
                  ? "border-sky-500/50 bg-sky-500/15 text-sky-100"
                  : "border-zinc-800 bg-zinc-900/70 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
              }`}
            >
              <span className="font-mono text-[10px] opacity-65">#{runNum}</span>
              {run.status === "running" ? (
                <Loader2 className="h-3 w-3 animate-spin text-sky-400" />
              ) : run.status === "waiting_quota" ? (
                <Clock className="h-3 w-3 text-amber-400" />
              ) : run.status === "succeeded" ? (
                <CheckCircle2 className="h-3 w-3 text-emerald-400" />
              ) : run.status === "failed" ? (
                <XCircle className="h-3 w-3 text-rose-400" />
              ) : (
                <AlertCircle className="h-3 w-3 text-zinc-500" />
              )}
              <span className="max-w-28 truncate font-medium">
                {run.agentName}
              </span>
              {run.phase === "supervisor" && (
                <ShieldCheck className="h-3 w-3 text-violet-400" />
              )}
              {(run.transport === "acp" ||
                run.transport === "codex_app_server") && (
                <Zap className="h-2.5 w-2.5 text-amber-300" />
              )}
              {run.transport === "codex_cloud" && (
                <Cloud className="h-2.5 w-2.5 text-indigo-300" />
              )}
              <span className="font-mono text-[10px] opacity-70">
                {formatDurationMs(
                  run.startedAtMs,
                  run.status === "running" || run.status === "waiting_quota"
                    ? nowTick
                    : run.endedAtMs,
                )}
              </span>
              {errCount > 0 && (
                <span className="rounded bg-rose-500/20 px-1 font-mono text-[9.5px] text-rose-300">
                  {errCount}
                </span>
              )}
            </button>
          );
        })}
      </div>

      {/* Filter & Search Toolbar */}
      {selectedRun && (
        <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800/80 bg-zinc-950 px-3 py-2">
          <div className="flex flex-wrap items-center gap-1.5">
            <div className="relative">
              <Search className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 text-zinc-500" />
              <input
                type="text"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="搜索日志关键词..."
                className="w-44 rounded-md border border-zinc-800 bg-zinc-900 py-1 pr-6 pl-6.5 text-[11px] text-zinc-200 placeholder-zinc-500 outline-none focus:border-sky-500/60"
              />
              {query && (
                <button
                  type="button"
                  onClick={() => setQuery("")}
                  className="absolute top-1/2 right-1.5 -translate-y-1/2 text-zinc-500 hover:text-zinc-200"
                >
                  <X className="h-3 w-3" />
                </button>
              )}
            </div>

            <div className="inline-flex rounded-md border border-zinc-800 bg-zinc-900/80 p-0.5 text-[10.5px]">
              {(
                [
                  ["all", `全部 (${counts.all})`],
                  ["tools", `工具 (${counts.tools})`],
                  ["errors", `报错 (${counts.errors})`],
                  ["stdout", `输出 (${counts.stdout})`],
                ] as const
              ).map(([key, label]) => (
                <button
                  key={key}
                  type="button"
                  onClick={() => setFilterKind(key)}
                  className={`rounded px-2 py-0.5 font-medium transition ${
                    filterKind === key
                      ? key === "errors"
                        ? "bg-rose-500/20 text-rose-200"
                        : "bg-sky-500/20 text-sky-200"
                      : "text-zinc-400 hover:text-zinc-200"
                  }`}
                >
                  {label}
                </button>
              ))}
            </div>
          </div>

          <div className="flex items-center gap-2 text-[10.5px] text-zinc-500">
            <span className="hidden sm:inline">
              {formatRelativeTime(selectedRun.startedAtMs)} · {selectedRun.trigger}
            </span>
            <button
              type="button"
              onClick={handleCopy}
              className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10.5px] text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
            >
              {copied ? (
                <>
                  <Check className="h-3 w-3 text-emerald-400" />
                  <span className="text-emerald-300">已复制</span>
                </>
              ) : (
                <>
                  <Copy className="h-3 w-3" />
                  <span>复制当前 ({filteredLogs.length})</span>
                </>
              )}
            </button>
          </div>
        </div>
      )}

      {/* Scrollable Raw Log Canvas */}
      <div className="relative min-h-0 flex-1 overflow-hidden bg-[#080a0f]">
        <div
          ref={scrollRef}
          onScroll={handleScroll}
          className="mc-code-surface mc-dark-terminal h-full overflow-y-auto p-3 font-mono"
        >
          {filteredLogs.length === 0 ? (
            <div className="flex h-full flex-col items-center justify-center gap-1.5 text-zinc-500">
              <Terminal className="h-4 w-4 opacity-50" />
              <span>
                {selectedRun?.status === "running" && !query && filterKind === "all"
                  ? "等待 Agent 输出日志..."
                  : "当前筛选条件下没有匹配的日志行"}
              </span>
            </div>
          ) : (
            filteredLogs.map((line) => (
              <div
                key={line.seq}
                className={`flex gap-2.5 rounded-xs px-1 hover:bg-zinc-900/60 ${
                  line.stream === "system"
                    ? "text-sky-400"
                    : line.stream === "stderr"
                      ? "bg-rose-500/[0.06] text-rose-300"
                      : "text-zinc-300"
                }`}
              >
                <span className="w-8 shrink-0 select-none text-right text-[10px] text-zinc-600">
                  {line.seq}
                </span>
                <span className="min-w-0 flex-1 break-words whitespace-pre-wrap">
                  {line.text || "\u00A0"}
                </span>
              </div>
            ))
          )}
        </div>

        {!pinnedToBottom && (
          <button
            type="button"
            onClick={jumpToBottom}
            className="absolute right-4 bottom-3 inline-flex items-center gap-1 rounded-full bg-zinc-900/95 px-3 py-1.5 text-[11px] font-medium text-sky-300 shadow-lg ring-1 ring-sky-500/40 backdrop-blur-xs transition hover:bg-zinc-800"
          >
            <ArrowDown className="h-3.5 w-3.5" />
            回到最新日志
          </button>
        )}
      </div>
    </div>
  );
}
