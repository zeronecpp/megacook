import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  Check,
  CheckCircle2,
  Copy,
  Filter,
  Loader2,
  Rocket,
  Search,
  Square,
  Terminal,
  Trash2,
  XCircle,
} from "lucide-react";
import type { TaskRunStatus, TaskRunSummary } from "../types";

interface TerminalPanelProps {
  runs: TaskRunSummary[];
  selectedRunId: string | null;
  onSelectRun: (runId: string) => void;
  onCancelRun: (runId: string) => void;
  onClearFinished: () => void;
}

function formatDuration(startedAt: number, endedAt: number | null, now: number): string {
  const ms = Math.max(0, (endedAt ?? now) - startedAt);
  const totalSec = Math.floor(ms / 1000);
  const min = Math.floor(totalSec / 60);
  const sec = totalSec % 60;
  return `${String(min).padStart(2, "0")}:${String(sec).padStart(2, "0")}`;
}

function StatusIcon({ status }: { status: TaskRunStatus }) {
  switch (status) {
    case "running":
      return <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />;
    case "succeeded":
      return <CheckCircle2 className="h-3.5 w-3.5 text-emerald-400" />;
    case "launched":
      return <Rocket className="h-3.5 w-3.5 text-violet-400" />;
    case "failed":
      return <XCircle className="h-3.5 w-3.5 text-rose-400" />;
    case "cancelled":
      return <AlertCircle className="h-3.5 w-3.5 text-zinc-400" />;
  }
}

function statusBadge(status: TaskRunStatus, exitCode: number | null) {
  switch (status) {
    case "running":
      return (
        <span className="rounded bg-sky-500/15 px-1.5 py-0.5 text-[11px] font-medium text-sky-300">
          运行中
        </span>
      );
    case "succeeded":
      return (
        <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 text-[11px] font-medium text-emerald-300">
          成功
        </span>
      );
    case "launched":
      return (
        <span className="rounded bg-violet-500/15 px-1.5 py-0.5 text-[11px] font-medium text-violet-300">
          已启动
        </span>
      );
    case "failed":
      return (
        <span className="rounded bg-rose-500/15 px-1.5 py-0.5 text-[11px] font-medium text-rose-300">
          失败{exitCode !== null ? ` (${exitCode})` : ""}
        </span>
      );
    case "cancelled":
      return (
        <span className="rounded bg-zinc-700/60 px-1.5 py-0.5 text-[11px] font-medium text-zinc-300">
          已停止
        </span>
      );
  }
}

const ERROR_RE =
  /\b(error|fatal|exception|failed)\b|Summary of conflicts:|(?:Text|Property|Tree) conflicts:|错误|失败|冲突/i;
const SVN_CONFLICT_LINE_RE =
  /^(?:C[ UCG]?[ B]?[ C]? {1,4}\S| C[ B]?[ C]? {1,4}\S|   C \S|[ADMRCX?!~ ][ MC][ L][ +][ SX][ KOTB]C \S|C[ MC][ L][ +][ SX][ KOTB][ C] \S|[ADMRCX?!~ ]C[ L][ +][ SX][ KOTB][ C] \S)/;
const WARN_RE = /\bwarning\b|警告/i;

function isErrorLine(line: { stream: string; text: string }): boolean {
  return (
    line.stream === "stderr" ||
    ERROR_RE.test(line.text) ||
    SVN_CONFLICT_LINE_RE.test(line.text)
  );
}

export function TerminalPanel({
  runs,
  selectedRunId,
  onSelectRun,
  onCancelRun,
  onClearFinished,
}: TerminalPanelProps) {
  const [onlyIssues, setOnlyIssues] = useState(false);
  const [logSearch, setLogSearch] = useState("");
  const [autoScroll, setAutoScroll] = useState(true);
  const [copied, setCopied] = useState(false);
  const [now, setNow] = useState(() => Date.now());
  const logContainerRef = useRef<HTMLDivElement | null>(null);

  const selectedRun = useMemo(
    () => runs.find((r) => r.runId === selectedRunId) ?? runs[0] ?? null,
    [runs, selectedRunId],
  );

  const hasRunning = runs.some((r) => r.status === "running");

  useEffect(() => {
    if (!hasRunning) return;
    const timer = window.setInterval(() => setNow(Date.now()), 500);
    return () => window.clearInterval(timer);
  }, [hasRunning]);

  const visibleLogs = useMemo(() => {
    if (!selectedRun) return [];
    const q = logSearch.trim().toLowerCase();
    return selectedRun.logs.filter((line) => {
      if (onlyIssues) {
        const isIssue = isErrorLine(line) || WARN_RE.test(line.text);
        if (!isIssue) return false;
      }
      if (q && !line.text.toLowerCase().includes(q)) return false;
      return true;
    });
  }, [selectedRun, onlyIssues, logSearch]);

  useEffect(() => {
    if (!autoScroll || !logContainerRef.current) return;
    logContainerRef.current.scrollTop = logContainerRef.current.scrollHeight;
  }, [visibleLogs.length, selectedRun?.runId, autoScroll]);

  const handleCopy = async () => {
    if (!selectedRun) return;
    const text = selectedRun.logs.map((l) => l.text).join("\n");
    try {
      await navigator.clipboard.writeText(text);
      setCopied(true);
      setTimeout(() => setCopied(false), 1500);
    } catch {
      // ignore clipboard errors
    }
  };

  return (
    <aside className="flex h-full min-h-0 flex-col border-l border-zinc-800/90 bg-zinc-950">
      {/* Run Tabs Strip */}
      <div className="flex items-center justify-between gap-2 border-b border-zinc-800/80 px-3 py-2">
        <div className="flex min-w-0 flex-1 items-center gap-1.5 overflow-x-auto pb-0.5">
          {runs.length === 0 ? (
            <div className="flex items-center gap-1.5 px-1 text-xs text-zinc-500">
              <Terminal className="h-3.5 w-3.5" />
              <span>任务输出终端</span>
            </div>
          ) : (
            runs.map((run) => {
              const active = run.runId === selectedRun?.runId;
              return (
                <button
                  key={run.runId}
                  onClick={() => onSelectRun(run.runId)}
                  className={`flex shrink-0 items-center gap-1.5 rounded-lg px-2.5 py-1 text-xs transition ${
                    active
                      ? "bg-zinc-800 text-zinc-100 ring-1 ring-zinc-700"
                      : "bg-zinc-900/60 text-zinc-400 hover:bg-zinc-900 hover:text-zinc-200"
                  }`}
                >
                  <StatusIcon status={run.status} />
                  {run.workspaceName && (
                    <span className="max-w-[72px] truncate rounded bg-zinc-950/70 px-1 py-0.2 text-[10px] text-zinc-400">
                      {run.workspaceName}
                    </span>
                  )}
                  <span className="max-w-[140px] truncate font-medium">
                    {run.taskName}
                  </span>
                </button>
              );
            })
          )}
        </div>

        {runs.some((r) => r.status !== "running") && (
          <button
            onClick={onClearFinished}
            title="清空已结束的历史记录"
            className="shrink-0 rounded-md p-1.5 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
        )}
      </div>

      {/* Selected Run Header + Controls */}
      {selectedRun ? (
        <>
          <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800/70 bg-zinc-900/40 px-3.5 py-2.5">
            <div className="min-w-0">
              <div className="flex items-center gap-2">
                <span className="truncate text-xs font-semibold text-zinc-100">
                  {selectedRun.taskName}
                </span>
                {selectedRun.workspaceName && (
                  <span className="rounded bg-zinc-800 px-1.5 py-0.5 text-[10.5px] font-medium text-zinc-300">
                    {selectedRun.workspaceName}
                  </span>
                )}
                {statusBadge(selectedRun.status, selectedRun.exitCode)}
                <span className="font-mono text-[11px] text-zinc-500">
                  {formatDuration(
                    selectedRun.startedAtMs,
                    selectedRun.endedAtMs,
                    now,
                  )}
                </span>
              </div>
              <p className="mt-0.5 truncate text-[11px] text-zinc-400">
                步骤 {Math.min(selectedRun.currentStep + 1, selectedRun.totalSteps)}/
                {Math.max(selectedRun.totalSteps, 1)} · {selectedRun.currentStepLabel}
              </p>
            </div>

            <div className="flex items-center gap-1.5">
              {selectedRun.status === "running" && (
                <button
                  onClick={() => onCancelRun(selectedRun.runId)}
                  className="flex items-center gap-1 rounded-md bg-rose-500/20 px-2.5 py-1 text-xs font-medium text-rose-300 ring-1 ring-rose-500/40 transition hover:bg-rose-500/30"
                >
                  <Square className="h-3 w-3 fill-current" />
                  停止进程树
                </button>
              )}

              <button
                onClick={() => setOnlyIssues((v) => !v)}
                className={`flex items-center gap-1 rounded-md px-2 py-1 text-[11px] font-medium transition ${
                  onlyIssues
                    ? "bg-amber-500/20 text-amber-300 ring-1 ring-amber-500/40"
                    : "bg-zinc-800/80 text-zinc-400 hover:text-zinc-200"
                }`}
                title="仅显示错误、警告与 stderr 输出"
              >
                <Filter className="h-3 w-3" />
                仅错/警
              </button>

              <button
                onClick={handleCopy}
                className="flex items-center gap-1 rounded-md bg-zinc-800/80 px-2 py-1 text-[11px] text-zinc-400 transition hover:text-zinc-200"
                title="复制全部日志"
              >
                {copied ? (
                  <Check className="h-3 w-3 text-emerald-400" />
                ) : (
                  <Copy className="h-3 w-3" />
                )}
                <span>{copied ? "已复制" : "复制"}</span>
              </button>
            </div>
          </div>

          {/* Search & Auto-scroll Bar */}
          <div className="flex items-center justify-between gap-2 border-b border-zinc-900 bg-zinc-950 px-3 py-1.5">
            <div className="relative flex-1">
              <Search className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 text-zinc-600" />
              <input
                type="text"
                value={logSearch}
                onChange={(e) => setLogSearch(e.target.value)}
                placeholder="筛选当前日志..."
                className="w-full rounded bg-zinc-900/70 py-1 pr-2 pl-7 text-[11px] text-zinc-300 placeholder-zinc-600 outline-none focus:ring-1 focus:ring-zinc-700"
              />
            </div>
            <label className="flex shrink-0 cursor-pointer items-center gap-1.5 text-[11px] text-zinc-500 select-none">
              <input
                type="checkbox"
                checked={autoScroll}
                onChange={(e) => setAutoScroll(e.target.checked)}
                className="h-3 w-3 accent-sky-500"
              />
              自动滚动 ({visibleLogs.length})
            </label>
          </div>

          {/* Log Stream */}
          <div
            ref={logContainerRef}
            onScroll={(e) => {
              const el = e.currentTarget;
              const atBottom =
                el.scrollHeight - el.scrollTop - el.clientHeight < 36;
              if (autoScroll && !atBottom) setAutoScroll(false);
            }}
            className="mc-code-surface mc-dark-terminal min-h-0 flex-1 overflow-y-auto bg-[#090a0d] p-3 font-mono"
          >
            {visibleLogs.length === 0 ? (
              <div className="py-8 text-center text-xs text-zinc-600">
                {selectedRun.status === "running"
                  ? "等待进程输出..."
                  : "当前筛选条件下没有日志"}
              </div>
            ) : (
              visibleLogs.map((line) => {
                let colorClass = "text-zinc-300";
                if (line.stream === "system") {
                  colorClass = "text-sky-400 font-medium";
                } else if (isErrorLine(line)) {
                  colorClass = "text-rose-400";
                } else if (WARN_RE.test(line.text)) {
                  colorClass = "text-amber-300";
                }
                return (
                  <div
                    key={line.seq}
                    className={`break-all whitespace-pre-wrap ${colorClass}`}
                  >
                    {line.text || "\u00A0"}
                  </div>
                );
              })
            )}
          </div>
        </>
      ) : (
        <div className="flex flex-1 flex-col items-center justify-center gap-2 p-8 text-center">
          <div className="flex h-11 w-11 items-center justify-center rounded-xl bg-zinc-900 ring-1 ring-zinc-800">
            <Terminal className="h-5 w-5 text-zinc-500" />
          </div>
          <p className="text-xs font-medium text-zinc-300">尚无执行记录</p>
          <p className="max-w-[240px] text-[11px] leading-relaxed text-zinc-500">
            点击左侧任意操作（如拉取 Git + SVN、编译 Editor、编译 TS 或启动 Editor），实时日志将显示在这里。
          </p>
        </div>
      )}
    </aside>
  );
}
