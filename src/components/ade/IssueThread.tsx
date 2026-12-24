import { useEffect, useMemo, useRef, useState } from "react";
import {
  AlertCircle,
  ArrowDown,
  Bot,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  Cloud,
  Copy,
  FileCode2,
  History,
  Loader2,
  RotateCcw,
  Search,
  ShieldCheck,
  Sparkles,
  Terminal,
  X,
  XCircle,
  Zap,
} from "lucide-react";
import type { AgentProfile, AgentRun, Issue, IssueComment } from "../../types";
import {
  formatClockTime,
  formatCountdownMs,
  formatDurationMs,
  formatRelativeTime,
} from "./config";
import { AgentAvatar, HumanAvatar } from "./Glyphs";
import {
  filterRunLogs,
  isErrorLogLine,
  isToolLogLine,
  type LogFilterKind,
} from "./IssueLogsView";
import { MarkdownView } from "./MarkdownView";
import { AttachmentThumbnails } from "./ImageAttachments";

export function extractRunStdout(run: AgentRun): string {
  const lines = run.logs
    .filter((l) => l.stream === "stdout")
    .map((l) => l.text);
  let start = 0;
  while (start < lines.length && lines[start].trim() === "") start++;
  let end = lines.length - 1;
  while (end >= start && lines[end].trim() === "") end--;
  return start <= end ? lines.slice(start, end + 1).join("\n") : "";
}

interface IssueThreadProps {
  issue: Issue;
  issueRuns: AgentRun[];
  agentMap: Map<string, AgentProfile>;
  nowTick: number;
  hasActiveRun: boolean;
  onRetryRun: (agentId: string, freshSession: boolean) => void;
  onResumeWaitingRunNow?: (runId: string) => Promise<void>;
  onCancelRun?: (runId: string) => Promise<void>;
  onOpenFileDiff: (filePath: string) => void;
  onInspectRunLogs: (runId: string) => void;
}

type UnifiedStreamItem =
  | {
      kind: "activity";
      key: string;
      ts: number;
      activity: Issue["activities"][number];
    }
  | {
      kind: "comment";
      key: string;
      ts: number;
      comment: IssueComment;
    }
  | {
      kind: "turn";
      key: string;
      ts: number;
      run: AgentRun;
      comment: IssueComment | null;
    };

export function IssueThread({
  issue,
  issueRuns,
  agentMap,
  nowTick,
  hasActiveRun,
  onRetryRun,
  onResumeWaitingRunNow,
  onCancelRun,
  onOpenFileDiff,
  onInspectRunLogs,
}: IssueThreadProps) {
  const [showActivities, setShowActivities] = useState(false);
  const [expandedProcessIds, setExpandedProcessIds] = useState<
    Record<string, boolean>
  >({});
  const [inlineFilterByRun, setInlineFilterByRun] = useState<
    Record<string, { kind: LogFilterKind; query: string }>
  >({});
  const [copiedId, setCopiedId] = useState<string | null>(null);
  const [pinnedToBottom, setPinnedToBottom] = useState(true);
  const scrollRef = useRef<HTMLDivElement | null>(null);

  const runById = useMemo(
    () => new Map(issueRuns.map((r) => [r.runId, r])),
    [issueRuns],
  );

  // Merge comments + runs into ONE chronological stream with ZERO duplicated output!
  const streamItems = useMemo<UnifiedStreamItem[]>(() => {
    const items: UnifiedStreamItem[] = [];
    const consumedRunIds = new Set<string>();

    for (const cmt of issue.comments) {
      const linkedRun = cmt.runId ? runById.get(cmt.runId) ?? null : null;
      if (linkedRun) {
        consumedRunIds.add(linkedRun.runId);
        items.push({
          kind: "turn",
          key: `turn-${linkedRun.runId}`,
          ts: linkedRun.startedAtMs,
          run: linkedRun,
          comment: cmt,
        });
      } else {
        items.push({
          kind: "comment",
          key: `cmt-${cmt.id}`,
          ts: cmt.createdAtMs,
          comment: cmt,
        });
      }
    }

    for (const run of issueRuns) {
      if (consumedRunIds.has(run.runId)) continue;
      items.push({
        kind: "turn",
        key: `turn-${run.runId}`,
        ts: run.startedAtMs,
        run,
        comment: null,
      });
    }

    if (showActivities) {
      for (const act of issue.activities) {
        // Skip noisy run_started / run_finished when the Turn card already tells the full story
        if (act.kind === "run_started" || act.kind === "run_finished") continue;
        items.push({
          kind: "activity",
          key: `act-${act.id}`,
          ts: act.createdAtMs,
          activity: act,
        });
      }
    }

    items.sort((a, b) => a.ts - b.ts);
    return items;
  }, [issue.comments, issue.activities, issueRuns, runById, showActivities]);

  const hiddenActivityCount = useMemo(
    () =>
      issue.activities.filter(
        (a) => a.kind !== "run_started" && a.kind !== "run_finished",
      ).length,
    [issue.activities],
  );

  // Track latest streaming log length for smart auto-scroll
  const activeRunLogLen = useMemo(() => {
    const running = issueRuns.find(
      (r) => r.status === "running" || r.status === "waiting_quota",
    );
    return running ? running.logs.length : 0;
  }, [issueRuns]);

  // Reset scroll pin on issue switch
  useEffect(() => {
    setPinnedToBottom(true);
    window.requestAnimationFrame(() => {
      if (scrollRef.current) {
        scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
      }
    });
  }, [issue.id]);

  // Smart auto-scroll: follow new messages/streaming ONLY if user hasn't scrolled up
  useEffect(() => {
    if (!pinnedToBottom || !scrollRef.current) return;
    scrollRef.current.scrollTop = scrollRef.current.scrollHeight;
  }, [streamItems.length, activeRunLogLen, pinnedToBottom]);

  const handleScroll = () => {
    const el = scrollRef.current;
    if (!el) return;
    const distance = el.scrollHeight - el.scrollTop - el.clientHeight;
    setPinnedToBottom(distance <= 56);
  };

  const jumpToBottom = () => {
    if (!scrollRef.current) return;
    scrollRef.current.scrollTo({
      top: scrollRef.current.scrollHeight,
      behavior: "smooth",
    });
    setPinnedToBottom(true);
  };

  const handleCopy = (id: string, text: string) => {
    void navigator.clipboard.writeText(text).then(() => {
      setCopiedId(id);
      window.setTimeout(() => {
        setCopiedId((cur) => (cur === id ? null : cur));
      }, 1500);
    });
  };

  const toggleProcess = (runId: string) => {
    setExpandedProcessIds((prev) => ({ ...prev, [runId]: !prev[runId] }));
  };

  return (
    <div className="relative flex min-h-0 flex-1 flex-col overflow-hidden">
      <div
        ref={scrollRef}
        onScroll={handleScroll}
        className="min-h-0 flex-1 space-y-3.5 overflow-y-auto px-4 py-4"
      >
        {/* Issue-level reference screenshots */}
        {(issue.attachments?.length ?? 0) > 0 && (
          <div className="rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-3 py-2.5">
            <div className="mb-1.5 text-[10.5px] font-medium text-zinc-400">
              Issue 附带图片（{issue.attachments!.length} 张）
            </div>
            <AttachmentThumbnails
              attachments={issue.attachments!}
              compact
            />
          </div>
        )}

        {/* Top subtle stream control row */}
        {hiddenActivityCount > 0 && (
          <div className="flex items-center justify-end">
            <button
              type="button"
              onClick={() => setShowActivities((v) => !v)}
              className="rounded-md px-2 py-0.5 text-[10.5px] text-zinc-500 transition hover:bg-zinc-900 hover:text-zinc-300"
            >
              {showActivities
                ? `隐藏状态流转记录 (${hiddenActivityCount})`
                : `显示状态流转记录 (${hiddenActivityCount})`}
            </button>
          </div>
        )}

        {streamItems.length === 0 ? (
          <div className="flex flex-col items-center justify-center rounded-2xl border border-dashed border-zinc-800/90 bg-zinc-900/25 px-6 py-12 text-center">
            <Bot className="h-7 w-7 text-zinc-600" />
            <p className="mt-2.5 text-xs font-medium text-zinc-300">
              还没有执行记录或讨论
            </p>
            <p className="mt-1 max-w-sm text-[11px] leading-relaxed text-zinc-500">
              点击上方「派发」启动负责人 Agent，或直接在下方输入框发送第一条任务指令开始对话。
            </p>
          </div>
        ) : (
          streamItems.map((item) => {
            if (item.kind === "activity") {
              const act = item.activity;
              return (
                <div
                  key={item.key}
                  className="flex items-center gap-2 px-1 text-[11px] text-zinc-500"
                >
                  <span className="h-1.5 w-1.5 shrink-0 rounded-full bg-zinc-700" />
                  <span className="font-medium text-zinc-400">
                    {act.actorName}
                  </span>
                  <span className="min-w-0 truncate">{act.summary}</span>
                  <span className="ml-auto shrink-0 text-[10px] text-zinc-600">
                    {formatRelativeTime(act.createdAtMs)}
                  </span>
                </div>
              );
            }

            if (item.kind === "comment") {
              const cmt = item.comment;
              const isHuman = cmt.authorType === "human";
              const cmtAgent =
                cmt.authorType === "agent"
                  ? agentMap.get(cmt.authorId)
                  : undefined;

              return (
                <div
                  key={item.key}
                  className={`rounded-2xl border p-3.5 ${
                    isHuman
                      ? "ml-4 border-zinc-700/70 bg-zinc-900/80"
                      : "border-sky-500/25 bg-sky-500/[0.04]"
                  }`}
                >
                  <div className="flex items-center justify-between gap-2">
                    <div className="flex items-center gap-2">
                      {cmtAgent ? (
                        <AgentAvatar agent={cmtAgent} size="xs" />
                      ) : (
                        <HumanAvatar size="xs" />
                      )}
                      <span className="text-xs font-semibold text-zinc-100">
                        {cmt.authorName}
                      </span>
                      {isHuman && (
                        <span className="rounded bg-zinc-800 px-1.5 py-0.5 text-[9.5px] text-zinc-400">
                          指令 / 追问
                        </span>
                      )}
                    </div>
                    <span className="text-[10px] text-zinc-500">
                      {formatRelativeTime(cmt.createdAtMs)}
                    </span>
                  </div>
                  {cmt.body.trim() && (
                    <div className="mt-2">
                      <MarkdownView content={cmt.body} />
                    </div>
                  )}
                  {(cmt.attachments?.length ?? 0) > 0 && (
                    <div className="mt-2.5">
                      <AttachmentThumbnails attachments={cmt.attachments!} />
                    </div>
                  )}
                </div>
              );
            }

            // Unified Agent Execution Turn Card
            const { run, comment } = item;
            const runAgent = agentMap.get(run.agentId);
            const stdoutText = extractRunStdout(run);
            const bodyText = stdoutText || comment?.body || "";
            const toolLogs = run.logs.filter(isToolLogLine);
            const stderrLogs = run.logs.filter(isErrorLogLine);
            const latestTool =
              toolLogs.length > 0 ? toolLogs[toolLogs.length - 1].text : null;
            const isProcessOpen = Boolean(expandedProcessIds[run.runId]);
            const isLiveTransport =
              run.transport === "acp" || run.transport === "codex_app_server";
            const inlineFilter = inlineFilterByRun[run.runId] ?? {
              kind: "all" as LogFilterKind,
              query: "",
            };
            const inlineFilteredLogs = isProcessOpen
              ? filterRunLogs(run.logs, inlineFilter.kind, inlineFilter.query)
              : [];

            return (
              <div
                key={item.key}
                className={`overflow-hidden rounded-2xl border transition ${
                  run.status === "waiting_quota"
                    ? "border-amber-500/45 bg-amber-500/[0.04] shadow-[0_0_24px_-12px_rgba(245,158,11,0.35)]"
                    : run.status === "running"
                      ? "border-sky-500/45 bg-sky-500/[0.04] shadow-[0_0_24px_-12px_rgba(56,189,248,0.45)]"
                      : run.status === "failed"
                        ? "border-rose-500/35 bg-rose-500/[0.03]"
                        : "border-zinc-800/90 bg-zinc-900/45"
                }`}
              >
                {/* Turn Card Header */}
                <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800/70 bg-zinc-950/60 px-3.5 py-2.5">
                  <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                    {runAgent ? (
                      <AgentAvatar
                        agent={runAgent}
                        size="xs"
                        working={run.status === "running"}
                      />
                    ) : (
                      <Bot className="h-3.5 w-3.5 text-zinc-400" />
                    )}
                    <span className="truncate text-xs font-semibold text-zinc-100">
                      {run.agentName}
                    </span>

                    {run.phase === "supervisor" && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-violet-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-violet-300 ring-1 ring-violet-500/30">
                        <ShieldCheck className="h-2.5 w-2.5" />
                        监控验收{run.round ? ` #${run.round}` : ""}
                      </span>
                    )}
                    {run.phase === "worker" && run.round && (
                      <span className="rounded bg-sky-500/12 px-1.5 py-0.5 font-mono text-[9.5px] font-medium text-sky-300">
                        托管 #{run.round}
                      </span>
                    )}
                    {isLiveTransport && (
                      <span
                        title={
                          run.transport === "codex_app_server"
                            ? "官方 Codex App Server 实时长会话（支持原生 turn/steer）"
                            : "ACP 实时长会话（支持中途插话）"
                        }
                        className="inline-flex items-center gap-0.5 rounded bg-amber-500/15 px-1.5 py-0.5 text-[9.5px] font-semibold text-amber-300 ring-1 ring-amber-500/30"
                      >
                        <Zap className="h-2.5 w-2.5" />
                        {run.transport === "codex_app_server"
                          ? "AppServer"
                          : "ACP"}
                      </span>
                    )}
                    {run.transport === "codex_cloud" && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-indigo-500/15 px-1.5 py-0.5 text-[9.5px] font-semibold text-indigo-300 ring-1 ring-indigo-500/30">
                        <Cloud className="h-2.5 w-2.5" />
                        Cloud
                      </span>
                    )}
                    {run.resumedSession && (
                      <span
                        title={
                          run.sessionId
                            ? `续接会话 ${run.sessionId}`
                            : "续接已有会话"
                        }
                        className="inline-flex items-center gap-0.5 rounded bg-emerald-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-emerald-300"
                      >
                        <History className="h-2.5 w-2.5" />
                        续接
                      </span>
                    )}
                    {run.remoteDetached && (
                      <span className="inline-flex items-center gap-0.5 rounded bg-cyan-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-cyan-300">
                        <Cloud className="h-2.5 w-2.5" />
                        SSH 脱管
                      </span>
                    )}
                  </div>

                  <div className="flex shrink-0 items-center gap-2">
                    <span className="font-mono text-[10px] text-zinc-500">
                      {formatDurationMs(
                        run.startedAtMs,
                        run.status === "running" ||
                          run.status === "waiting_quota"
                          ? nowTick
                          : run.endedAtMs,
                      )}
                    </span>
                    <TurnStatusBadge status={run.status} />
                    {bodyText && (
                      <button
                        type="button"
                        onClick={() => handleCopy(run.runId, bodyText)}
                        title="复制本轮 Markdown 输出"
                        className="rounded p-1 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
                      >
                        {copiedId === run.runId ? (
                          <Check className="h-3 w-3 text-emerald-400" />
                        ) : (
                          <Copy className="h-3 w-3" />
                        )}
                      </button>
                    )}
                    <button
                      type="button"
                      onClick={() => onInspectRunLogs(run.runId)}
                      title="在「原始日志」标签页中全量检索本轮日志"
                      className="rounded p-1 text-zinc-500 transition hover:bg-zinc-800 hover:text-sky-300"
                    >
                      <Terminal className="h-3 w-3" />
                    </button>
                  </div>
                </div>

                {/* Quota-Reset Auto-Resume Cooldown Banner */}
                {run.status === "waiting_quota" && run.quotaWait && (
                  <div className="border-b border-amber-500/25 bg-amber-500/[0.08] px-3.5 py-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <div className="flex min-w-0 flex-wrap items-center gap-2 text-[11px] font-semibold text-amber-200">
                        <Clock className="h-3.5 w-3.5 shrink-0 text-amber-400" />
                        <span>
                          额度冷却中 · 预计{" "}
                          <span className="font-mono">
                            {formatClockTime(run.quotaWait.resumeAtMs)}
                          </span>{" "}
                          自动续跑（剩余{" "}
                          <span className="font-mono text-amber-300">
                            {formatCountdownMs(
                              run.quotaWait.resumeAtMs,
                              nowTick,
                            )}
                          </span>
                          ）
                        </span>
                        <span className="rounded bg-amber-500/15 px-1.5 py-0.5 font-mono text-[9.5px] text-amber-300 ring-1 ring-amber-500/30">
                          第 {run.quotaWait.attempt}/
                          {run.quotaWait.maxAttempts} 次
                        </span>
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {onResumeWaitingRunNow && (
                          <button
                            type="button"
                            onClick={() =>
                              void onResumeWaitingRunNow(run.runId)
                            }
                            className="inline-flex items-center gap-1 rounded-md bg-amber-500/20 px-2 py-1 text-[10.5px] font-medium text-amber-100 ring-1 ring-amber-500/45 transition hover:bg-amber-500/30"
                          >
                            <RotateCcw className="h-3 w-3" />
                            立即重试
                          </button>
                        )}
                        {onCancelRun && (
                          <button
                            type="button"
                            onClick={() => void onCancelRun(run.runId)}
                            className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10.5px] font-medium text-zinc-300 ring-1 ring-zinc-700 transition hover:bg-rose-500/20 hover:text-rose-200 hover:ring-rose-500/40"
                          >
                            <X className="h-3 w-3" />
                            取消等待
                          </button>
                        )}
                      </div>
                    </div>
                    <p className="mt-1.5 break-words font-mono text-[10.5px] leading-4 text-amber-100/80">
                      {run.quotaWait.parsedResetTime
                        ? "已解析重置时间（+45s 安全缓冲）· "
                        : "未解析到明确重置时间，按退避策略等待 · "}
                      {run.quotaWait.reason}
                    </p>
                  </div>
                )}

                {/* Pinned Failure / Stderr Diagnostic Banner + One-Click Retry */}
                {run.status === "failed" && (
                  <div className="border-b border-rose-500/25 bg-rose-500/[0.07] px-3.5 py-2.5">
                    <div className="flex flex-wrap items-center justify-between gap-2">
                      <span className="inline-flex items-center gap-1.5 text-[11px] font-semibold text-rose-300">
                        <XCircle className="h-3.5 w-3.5 shrink-0" />
                        本轮执行异常结束
                        {run.exitCode !== null ? ` (exit ${run.exitCode})` : ""}
                      </span>
                      {!hasActiveRun && agentMap.has(run.agentId) && (
                        <div className="flex items-center gap-1.5">
                          <button
                            type="button"
                            onClick={() => onRetryRun(run.agentId, false)}
                            className="inline-flex items-center gap-1 rounded-md bg-rose-500/20 px-2 py-1 text-[10.5px] font-medium text-rose-200 ring-1 ring-rose-500/40 transition hover:bg-rose-500/30"
                          >
                            <RotateCcw className="h-3 w-3" />
                            重试
                          </button>
                          <button
                            type="button"
                            onClick={() => onRetryRun(run.agentId, true)}
                            className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10.5px] font-medium text-zinc-300 ring-1 ring-zinc-700 transition hover:bg-zinc-800"
                          >
                            <Sparkles className="h-3 w-3" />
                            新开会话重试
                          </button>
                        </div>
                      )}
                    </div>
                    {stderrLogs.length > 0 && (
                      <pre className="mt-2 max-h-32 overflow-y-auto whitespace-pre-wrap rounded-lg bg-[#080a0f] p-2 font-mono text-[10.5px] leading-4 text-rose-200/95 ring-1 ring-rose-500/20">
                        {stderrLogs
                          .slice(-8)
                          .map((l) => l.text)
                          .join("\n")}
                      </pre>
                    )}
                  </div>
                )}

                {/* Collapsible Execution Process Bar (Live tool indicator + inline filtered logs) */}
                {(run.logs.length > 0 || run.status === "running") && (
                  <div className="border-b border-zinc-800/70 bg-zinc-950/40">
                    <button
                      type="button"
                      onClick={() => toggleProcess(run.runId)}
                      className="flex w-full items-center justify-between gap-2 px-3.5 py-1.5 text-left text-[11px] transition hover:bg-zinc-900/60"
                    >
                      <div className="flex min-w-0 items-center gap-1.5">
                        {isProcessOpen ? (
                          <ChevronDown className="h-3 w-3 shrink-0 text-zinc-500" />
                        ) : (
                          <ChevronRight className="h-3 w-3 shrink-0 text-zinc-500" />
                        )}
                        {run.status === "running" ? (
                          <>
                            <Loader2 className="h-3 w-3 shrink-0 animate-spin text-sky-400" />
                            <span className="truncate font-mono text-sky-200">
                              {latestTool ?? "正在连接模型并思考..."}
                            </span>
                          </>
                        ) : (
                          <span className="text-zinc-400">
                            执行过程
                            {toolLogs.length > 0
                              ? ` · 调用 ${toolLogs.length} 次工具`
                              : ""}
                            {` · ${run.logs.length} 行日志`}
                          </span>
                        )}
                      </div>
                      <div className="flex shrink-0 items-center gap-1.5">
                        {stderrLogs.length > 0 && run.status !== "failed" && (
                          <span className="rounded bg-rose-500/15 px-1.5 py-0.5 font-mono text-[9.5px] text-rose-300">
                            {stderrLogs.length} 警告/错误
                          </span>
                        )}
                        <span className="text-[10px] text-zinc-500">
                          {isProcessOpen ? "收起" : "展开"}
                        </span>
                      </div>
                    </button>

                    {isProcessOpen && (
                      <div className="border-t border-zinc-800/70 bg-[#080a0f]">
                        {/* Inline quick filter */}
                        <div className="flex flex-wrap items-center justify-between gap-1.5 border-b border-zinc-900 px-3 py-1.5">
                          <div className="inline-flex rounded border border-zinc-800 bg-zinc-950 p-0.5 text-[10px]">
                            {(
                              [
                                ["all", "全部"],
                                ["tools", `工具 (${toolLogs.length})`],
                                ["errors", `报错 (${stderrLogs.length})`],
                              ] as const
                            ).map(([k, lbl]) => (
                              <button
                                key={k}
                                type="button"
                                onClick={() =>
                                  setInlineFilterByRun((prev) => ({
                                    ...prev,
                                    [run.runId]: { ...inlineFilter, kind: k },
                                  }))
                                }
                                className={`rounded px-1.5 py-0.5 transition ${
                                  inlineFilter.kind === k
                                    ? "bg-sky-500/20 text-sky-200"
                                    : "text-zinc-400 hover:text-zinc-200"
                                }`}
                              >
                                {lbl}
                              </button>
                            ))}
                          </div>
                          <div className="relative">
                            <Search className="pointer-events-none absolute top-1/2 left-1.5 h-2.5 w-2.5 -translate-y-1/2 text-zinc-500" />
                            <input
                              type="text"
                              value={inlineFilter.query}
                              onChange={(e) =>
                                setInlineFilterByRun((prev) => ({
                                  ...prev,
                                  [run.runId]: {
                                    ...inlineFilter,
                                    query: e.target.value,
                                  },
                                }))
                              }
                              placeholder="筛选..."
                              className="w-32 rounded border border-zinc-800 bg-zinc-950 py-0.5 pr-5 pl-5 text-[10px] text-zinc-200 placeholder-zinc-600 outline-none focus:border-sky-500/60"
                            />
                            {inlineFilter.query && (
                              <button
                                type="button"
                                onClick={() =>
                                  setInlineFilterByRun((prev) => ({
                                    ...prev,
                                    [run.runId]: { ...inlineFilter, query: "" },
                                  }))
                                }
                                className="absolute top-1/2 right-1 -translate-y-1/2 text-zinc-500 hover:text-zinc-200"
                              >
                                <X className="h-2.5 w-2.5" />
                              </button>
                            )}
                          </div>
                        </div>

                        <div className="mc-code-surface max-h-60 overflow-y-auto px-3 py-2 font-mono">
                          {inlineFilteredLogs.length === 0 ? (
                            <div className="text-zinc-600">无匹配日志</div>
                          ) : (
                            inlineFilteredLogs.map((l) => (
                              <div
                                key={l.seq}
                                className={`break-words whitespace-pre-wrap ${
                                  l.stream === "system"
                                    ? "text-sky-400"
                                    : l.stream === "stderr"
                                      ? "text-rose-400"
                                      : "text-zinc-300"
                                }`}
                              >
                                {l.text || "\u00A0"}
                              </div>
                            ))
                          )}
                        </div>
                      </div>
                    )}
                  </div>
                )}

                {/* Primary Rendered Markdown Output */}
                <div className="px-4 py-3">
                  {bodyText ? (
                    <MarkdownView
                      content={bodyText}
                      cloudRunId={run.transport === "codex_cloud" ? run.runId : undefined}
                    />
                  ) : run.status === "running" ? (
                    <div className="flex items-center gap-2 py-2 text-xs text-zinc-400">
                      <Loader2 className="h-3.5 w-3.5 animate-spin text-sky-400" />
                      <span>Agent 正在分析与生成回复...</span>
                    </div>
                  ) : (
                    <p className="text-xs text-zinc-500">
                      本次运行无文本回复（可展开上方「执行过程」或查看「原始日志」）。
                    </p>
                  )}
                </div>

                {/* Clickable Changed Files Strip -> jumps straight to Real File Diff */}
                {run.changedFiles.length > 0 && (
                  <div className="flex flex-wrap items-center gap-1.5 border-t border-zinc-800/70 bg-zinc-950/50 px-3.5 py-2">
                    <span className="text-[10px] font-medium text-zinc-500">
                      修改了 {run.changedFiles.length} 个文件:
                    </span>
                    {run.changedFiles.slice(0, 12).map((file) => (
                      <button
                        key={file}
                        type="button"
                        onClick={() => onOpenFileDiff(file)}
                        title={`点击查看 ${file} 的真实 Git Diff`}
                        className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-emerald-300 ring-1 ring-zinc-800 transition hover:bg-emerald-500/15 hover:ring-emerald-500/40"
                      >
                        <FileCode2 className="h-2.5 w-2.5" />
                        {file}
                      </button>
                    ))}
                    {run.changedFiles.length > 12 && (
                      <button
                        type="button"
                        onClick={() => onOpenFileDiff(run.changedFiles[0])}
                        className="text-[10px] text-emerald-400 hover:underline"
                      >
                        +{run.changedFiles.length - 12} 查看全部 Diff
                      </button>
                    )}
                  </div>
                )}
              </div>
            );
          })
        )}
      </div>

      {/* Floating Smart Auto-Scroll Resume Pill */}
      {!pinnedToBottom && (
        <button
          type="button"
          onClick={jumpToBottom}
          className="absolute right-4 bottom-3 inline-flex items-center gap-1 rounded-full bg-zinc-900/95 px-3 py-1.5 text-[11px] font-medium text-sky-300 shadow-lg ring-1 ring-sky-500/40 backdrop-blur-xs transition hover:bg-zinc-800"
        >
          <ArrowDown className="h-3.5 w-3.5" />
          {hasActiveRun ? "回到实时输出" : "回到最新"}
        </button>
      )}
    </div>
  );
}

function TurnStatusBadge({ status }: { status: AgentRun["status"] }) {
  switch (status) {
    case "running":
      return (
        <span className="inline-flex items-center gap-1 rounded bg-sky-500/15 px-1.5 py-0.5 text-[10px] font-medium text-sky-300">
          <Loader2 className="h-2.5 w-2.5 animate-spin" />
          运行中
        </span>
      );
    case "waiting_quota":
      return (
        <span className="inline-flex items-center gap-1 rounded bg-amber-500/15 px-1.5 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/30">
          <Clock className="h-2.5 w-2.5" />
          等待额度重置
        </span>
      );
    case "succeeded":
      return (
        <span className="inline-flex items-center gap-1 rounded bg-emerald-500/15 px-1.5 py-0.5 text-[10px] font-medium text-emerald-300">
          <CheckCircle2 className="h-2.5 w-2.5" />
          完成
        </span>
      );
    case "failed":
      return (
        <span className="inline-flex items-center gap-1 rounded bg-rose-500/15 px-1.5 py-0.5 text-[10px] font-medium text-rose-300">
          <XCircle className="h-2.5 w-2.5" />
          失败
        </span>
      );
    case "cancelled":
      return (
        <span className="inline-flex items-center gap-1 rounded bg-zinc-800 px-1.5 py-0.5 text-[10px] font-medium text-zinc-400">
          <AlertCircle className="h-2.5 w-2.5" />
          已停止
        </span>
      );
  }
}
