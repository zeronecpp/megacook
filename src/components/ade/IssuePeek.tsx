import { memo, useCallback, useDeferredValue, useEffect, useMemo, useState } from "react";
import {
  Archive,
  ArchiveRestore,
  Check,
  CheckCircle2,
  ChevronDown,
  ChevronRight,
  Clock,
  Cloud,
  Expand,
  FileCode2,
  GitBranch,
  History,
  Loader2,
  Maximize2,
  MessageSquare,
  Minimize2,
  PanelRight,
  Play,
  RotateCcw,
  Send,
  SlidersHorizontal,
  Sparkles,
  Square,
  Terminal,
  Trash2,
  X,
  Zap,
} from "lucide-react";
import { adeApi } from "../../api/ade";
import type {
  AddCommentRequest,
  AgentProfile,
  AgentProvider,
  AgentRun,
  AgentSessionRecord,
  ImageAttachment,
  Issue,
  IssuePriority,
  IssueStatus,
  RuntimeInfo,
  UpdateIssueRequest,
  WorkspaceDiffInfo,
  WorkspaceEntry,
} from "../../types";
import {
  filterCompatibleAgents,
  getWorkspaceColorMeta,
  workspaceKindLabel,
} from "../workspaceMeta";
import {
  BUILT_IN_STATUS_ORDER,
  PRESET_LABELS,
  PRIORITY_META,
  PRIORITY_ORDER,
  STATUS_META,
  labelChipStyle,
} from "./config";
import { AgentAvatar, StatusIcon } from "./Glyphs";
import { IssueDiffView } from "./IssueDiffView";
import { IssueLogsView } from "./IssueLogsView";
import { IssueThread } from "./IssueThread";
import { LiveElapsed } from "./LiveClock";
import {
  AttachmentThumbnails,
  ImagePickButton,
  extractClipboardImages,
  extractDroppedImages,
  uploadImageFiles,
} from "./ImageAttachments";

const PEEK_WIDTH_KEY = "megacook.issuePeekWidth";
const DEFAULT_PEEK_WIDTH = 680;
const MIN_PEEK_WIDTH = 480;
const SPLIT_LAYOUT_THRESHOLD = 920;

type DetailTab = "thread" | "diff" | "logs";

function loadInitialPeekWidth(): number {
  try {
    const raw = localStorage.getItem(PEEK_WIDTH_KEY);
    if (raw) {
      const n = Number(raw);
      if (Number.isFinite(n) && n >= MIN_PEEK_WIDTH) {
        return Math.min(n, Math.floor(window.innerWidth * 0.92));
      }
    }
  } catch {
    // ignore
  }
  return DEFAULT_PEEK_WIDTH;
}

function providerSupportsSessionResume(provider: AgentProvider): boolean {
  return (
    provider === "cursor" ||
    provider === "claude" ||
    provider === "codebuddy" ||
    provider === "codex" ||
    provider === "antigravity" ||
    provider === "gemini"
  );
}

function agentHostKey(
  agent: AgentProfile,
  workspace?: WorkspaceEntry | null,
): string {
  if (workspace) {
    if (workspace.target.kind === "ssh") {
      const user = workspace.target.user.trim();
      const host = workspace.target.host.trim();
      const port = workspace.target.port ?? 0;
      const cwd = workspace.target.remoteCwd.trim();
      return `ssh:${user}@${host}:${port}:${cwd}`;
    }
    if (workspace.target.kind === "codex_cloud") {
      const envId = workspace.target.envId.trim();
      return `cloud:${envId && envId !== "asenvcfg_base" ? envId : "default"}`;
    }
    return "local";
  }
  if (agent.ssh?.enabled && agent.ssh.host.trim()) {
    const user = agent.ssh.user.trim();
    const host = agent.ssh.host.trim();
    const port = agent.ssh.port ?? 0;
    const cwd = agent.ssh.remoteCwd.trim();
    return `ssh:${user}@${host}:${port}:${cwd}`;
  }
  if (agent.provider === "codex" && agent.codexCloud?.enabled) {
    const envId = agent.codexCloud.envId.trim();
    return `cloud:${envId && envId !== "asenvcfg_base" ? envId : "default"}`;
  }
  return "local";
}

function findMentionedAgentInText(
  text: string,
  agents: AgentProfile[],
): AgentProfile | null {
  const lower = text.toLowerCase();
  for (const agent of agents) {
    const needle = `@${agent.name.toLowerCase()}`;
    const idx = lower.indexOf(needle);
    if (idx < 0) continue;
    const end = idx + needle.length;
    const nextChar = lower[end];
    if (!nextChar || /\s|[,.;:!?，。；：！？]/.test(nextChar)) {
      return agent;
    }
  }
  return null;
}

function findSavedSessionForAgent(
  issueId: string,
  agent: AgentProfile | null,
  sessions: AgentSessionRecord[],
  workspace: WorkspaceEntry | null,
): AgentSessionRecord | null {
  if (!agent || !providerSupportsSessionResume(agent.provider)) return null;
  const hostKey = agentHostKey(agent, workspace);
  return (
    sessions.find(
      (s) =>
        s.issueId === issueId &&
        s.agentId === agent.id &&
        s.provider === agent.provider &&
        s.hostKey === hostKey,
    ) ?? null
  );
}

interface IssueComposerProps {
  issueId: string;
  issueStatus: IssueStatus;
  issueWorkspace: WorkspaceEntry | null;
  agents: AgentProfile[];
  assignedAgent: AgentProfile | null;
  sessions: AgentSessionRecord[];
  activeRunId: string | null;
  activeRunAgentName: string | null;
  activeRunTransport?: AgentRun["transport"];
  canLiveSteer: boolean;
  onAddComment: (req: AddCommentRequest) => Promise<void>;
  onSwitchToThread: () => void;
}

/**
 * Isolated bottom comment/steer composer so typing keystrokes never triggers re-renders
 * of IssuePeek, IssueThread, or historical MarkdownView blocks in long conversations.
 */
const IssueComposer = memo(function IssueComposer({
  issueId,
  issueStatus,
  issueWorkspace,
  agents,
  assignedAgent,
  sessions,
  activeRunId,
  activeRunAgentName,
  activeRunTransport,
  canLiveSteer,
  onAddComment,
  onSwitchToThread,
}: IssueComposerProps) {
  const [commentBody, setCommentBody] = useState("");
  const [commentAttachments, setCommentAttachments] = useState<ImageAttachment[]>([]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [draggingCommentImg, setDraggingCommentImg] = useState(false);
  const [triggerAgentEnabled, setTriggerAgentEnabled] = useState(true);
  const [preferFreshSession, setPreferFreshSession] = useState(false);
  const [submittingComment, setSubmittingComment] = useState(false);

  useEffect(() => {
    setCommentAttachments([]);
    setAttachmentError(null);
    setTriggerAgentEnabled(true);
    setPreferFreshSession(false);
  }, [issueId]);

  const deferredCommentBody = useDeferredValue(commentBody);
  const commentRouting = useMemo(() => {
    const trimmed = deferredCommentBody.trim();
    const lower = trimmed.toLowerCase();
    const isNoteSlash =
      lower === "/note" ||
      lower.startsWith("/note ") ||
      lower.startsWith("/note\n");
    const isFreshSlash =
      lower === "/fresh" ||
      lower.startsWith("/fresh ") ||
      lower.startsWith("/fresh\n");
    const mentioned = findMentionedAgentInText(trimmed, agents);
    const targetAgent = mentioned ?? assignedAgent;
    const reason: "mention" | "assignee" | null = mentioned
      ? "mention"
      : assignedAgent
        ? "assignee"
        : null;
    const savedSession = findSavedSessionForAgent(
      issueId, targetAgent, sessions, issueWorkspace,
    );
    const willTrigger =
      Boolean(targetAgent) && !isNoteSlash && triggerAgentEnabled;
    const willFresh = isFreshSlash || preferFreshSession;
    return {
      isNoteSlash,
      isFreshSlash,
      targetAgent,
      reason,
      savedSession,
      willTrigger,
      willFresh,
    };
  }, [
    deferredCommentBody,
    agents,
    assignedAgent,
    sessions,
    issueId,
    issueWorkspace,
    triggerAgentEnabled,
    preferFreshSession,
  ]);

  const handleUploadCommentFiles = async (files: File[]) => {
    if (files.length === 0) return;
    setAttachmentError(null);
    try {
      const saved = await uploadImageFiles(files);
      if (saved.length > 0) {
        setCommentAttachments((prev) => [...prev, ...saved]);
      }
    } catch (err) {
      setAttachmentError(err instanceof Error ? err.message : String(err));
    }
  };

  const handlePostComment = async (e: React.FormEvent) => {
    e.preventDefault();
    const trimmed = commentBody.trim();
    if (!trimmed && commentAttachments.length === 0) return;
    // Compute routing synchronously from live commentBody on submit so fast Ctrl+Enter never uses a stale deferred value
    const lower = trimmed.toLowerCase();
    const isNoteSlash =
      lower === "/note" ||
      lower.startsWith("/note ") ||
      lower.startsWith("/note\n");
    const isFreshSlash =
      lower === "/fresh" ||
      lower.startsWith("/fresh ") ||
      lower.startsWith("/fresh\n");
    const mentioned = findMentionedAgentInText(trimmed, agents);
    const targetAgent = mentioned ?? assignedAgent;
    const willTrigger =
      Boolean(targetAgent) && !isNoteSlash && triggerAgentEnabled;
    const willFresh = isFreshSlash || preferFreshSession;

    setSubmittingComment(true);
    setAttachmentError(null);
    try {
      if (canLiveSteer && activeRunId && !isNoteSlash) {
        await adeApi.steerAgentRun(activeRunId, trimmed, commentAttachments);
        await onAddComment({
          issueId,
          body: trimmed
            ? `⚡ **[中途插话]** ${trimmed}`
            : `⚡ **[中途插话]**（附带 ${commentAttachments.length} 张图片）`,
          attachments: commentAttachments,
          triggerAgent: false,
        });
        setCommentBody("");
        setCommentAttachments([]);
        onSwitchToThread();
        return;
      }

      await onAddComment({
        issueId,
        body: trimmed,
        attachments: commentAttachments,
        triggerAgent: willTrigger,
        targetAgentId: targetAgent?.id ?? null,
        freshSession: willFresh,
      });
      setCommentBody("");
      setCommentAttachments([]);
      setPreferFreshSession(false);
      onSwitchToThread();
    } finally {
      setSubmittingComment(false);
    }
  };

  return (
    <form
      onSubmit={handlePostComment}
      className="border-t border-zinc-800/80 bg-zinc-950 p-3"
    >
      {agents.length > 0 && (
        <div className="mb-1.5 flex flex-wrap items-center gap-1">
          <span className="text-[10px] text-zinc-500">@ 切换 Agent:</span>
          {agents.map((a) => (
            <button
              key={a.id}
              type="button"
              onClick={() =>
                setCommentBody((prev) =>
                  prev ? `${prev} @${a.name} ` : `@${a.name} `,
                )
              }
              className="rounded-md bg-zinc-900 px-1.5 py-0.5 text-[10px] font-medium text-zinc-400 ring-1 ring-zinc-800 transition hover:bg-sky-500/15 hover:text-sky-300 hover:ring-sky-500/35"
            >
              @{a.name}
            </button>
          ))}
        </div>
      )}

      {commentAttachments.length > 0 && (
        <div className="mb-2">
          <AttachmentThumbnails
            attachments={commentAttachments}
            onRemove={(id) =>
              setCommentAttachments((prev) => prev.filter((a) => a.id !== id))
            }
            compact
          />
        </div>
      )}

      {attachmentError && (
        <p className="mb-1.5 text-[11px] text-rose-400">{attachmentError}</p>
      )}

      <div
        className={`flex items-end gap-2 rounded-xl transition ${
          draggingCommentImg ? "ring-2 ring-sky-500/60" : ""
        }`}
        onDragOver={(e) => {
          e.preventDefault();
          setDraggingCommentImg(true);
        }}
        onDragLeave={() => setDraggingCommentImg(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDraggingCommentImg(false);
          void handleUploadCommentFiles(extractDroppedImages(e));
        }}
      >
        <textarea
          rows={2}
          value={commentBody}
          onChange={(e) => setCommentBody(e.target.value)}
          onPaste={(e) => {
            const imgs = extractClipboardImages(e);
            if (imgs.length > 0) {
              e.preventDefault();
              void handleUploadCommentFiles(imgs);
            }
          }}
          onKeyDown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === "Enter") {
              e.preventDefault();
              void handlePostComment(e);
            }
          }}
          placeholder={
            canLiveSteer && activeRunId
              ? activeRunTransport === "codex_app_server"
                ? `⚡ Codex App Server 运行中：输入指令或 Ctrl+V 贴图即可原生 turn/steer 纠偏 ${activeRunAgentName ?? ""}（Ctrl+Enter 发送）...`
                : `⚡ ACP 运行中：输入指令或 Ctrl+V 贴图即可中途插话纠偏 ${activeRunAgentName ?? ""}（Ctrl+Enter 发送）...`
              : assignedAgent
                ? `输入修改意见、追问或 Ctrl+V 贴图，发送后自动唤醒 ${assignedAgent.name}（/note 仅评论，/fresh 新会话，Ctrl+Enter 发送）...`
                : "发表评论、Ctrl+V 贴图，或输入 @AgentName 唤醒对应 Agent 执行（Ctrl+Enter 发送）..."
          }
          className={`flex-1 resize-none rounded-xl border bg-zinc-900 px-3 py-2 text-xs text-zinc-200 placeholder-zinc-500 outline-none ${
            canLiveSteer && !commentRouting.isNoteSlash
              ? "border-amber-500/45 focus:border-amber-400"
              : "border-zinc-800 focus:border-sky-500"
          }`}
        />
        <div className="flex shrink-0 items-center gap-1.5">
          <ImagePickButton
            onUploaded={(saved) =>
              setCommentAttachments((prev) => [...prev, ...saved])
            }
            onError={setAttachmentError}
            disabled={submittingComment}
          />
          <button
            type="submit"
            disabled={
              submittingComment ||
              (!commentBody.trim() && commentAttachments.length === 0)
            }
            className={`flex h-9 w-9 shrink-0 items-center justify-center rounded-xl text-zinc-950 transition disabled:bg-zinc-800 disabled:text-zinc-500 ${
              canLiveSteer && !commentRouting.isNoteSlash
                ? "bg-amber-400 hover:bg-amber-300"
                : "bg-sky-500 hover:bg-sky-400"
            }`}
            title={
              canLiveSteer && activeRunId && !commentRouting.isNoteSlash
                ? `⚡ 中途插话纠偏 ${activeRunAgentName ?? ""}`
                : commentRouting.willTrigger && commentRouting.targetAgent
                  ? `发送并唤醒 ${commentRouting.targetAgent.name}`
                  : "仅发送评论"
            }
          >
            {canLiveSteer && !commentRouting.isNoteSlash ? (
              <Zap className="h-4 w-4" />
            ) : (
              <Send className="h-4 w-4" />
            )}
          </button>
        </div>
      </div>

      {/* Live Trigger Preview & Session Resume Controls */}
      <div className="mt-2 flex flex-wrap items-center justify-between gap-2 text-[10.5px]">
        {canLiveSteer && activeRunId && !commentRouting.isNoteSlash ? (
          <span className="inline-flex items-center gap-1.5 rounded-md bg-amber-500/12 px-2 py-0.5 font-medium text-amber-300 ring-1 ring-amber-500/35">
            <Zap className="h-3 w-3" />
            {activeRunTransport === "codex_app_server"
              ? `原生中途插话 (Codex turn/steer) → 直接注入 ${activeRunAgentName ?? ""}`
              : `实时中途插话 (ACP Steer) → 纠偏 ${activeRunAgentName ?? ""}`}
          </span>
        ) : commentRouting.isNoteSlash ? (
          <span className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-0.5 text-zinc-400 ring-1 ring-zinc-800">
            仅记录评论（/note 不唤醒 Agent）
          </span>
        ) : commentRouting.targetAgent ? (
          <div className="flex flex-wrap items-center gap-1.5">
            <button
              type="button"
              onClick={() => setTriggerAgentEnabled((v) => !v)}
              className={`inline-flex items-center gap-1.5 rounded-md px-2 py-0.5 font-medium ring-1 transition ${
                triggerAgentEnabled
                  ? "bg-sky-500/12 text-sky-200 ring-sky-500/35 hover:bg-sky-500/20"
                  : "bg-zinc-900 text-zinc-400 ring-zinc-800 hover:text-zinc-200"
              }`}
            >
              <span
                className={`flex h-3 w-3 items-center justify-center rounded-xs border ${
                  triggerAgentEnabled
                    ? "border-sky-400 bg-sky-400 text-zinc-950"
                    : "border-zinc-600 bg-transparent"
                }`}
              >
                {triggerAgentEnabled && (
                  <Check className="h-2.5 w-2.5 stroke-[3]" />
                )}
              </span>
              <span>
                {triggerAgentEnabled ? "发送后唤醒" : "仅发送评论（不唤醒"}
              </span>
              <AgentAvatar agent={commentRouting.targetAgent} size="xs" />
              <span className="text-zinc-100">
                {commentRouting.targetAgent.name}
              </span>
              <span className="text-[9.5px] text-zinc-400">
                {commentRouting.reason === "mention" ? "@提及" : "当前负责人"}
                {!triggerAgentEnabled ? "）" : ""}
              </span>
            </button>

            {triggerAgentEnabled && commentRouting.savedSession && (
              <button
                type="button"
                disabled={commentRouting.isFreshSlash}
                onClick={() => setPreferFreshSession((v) => !v)}
                className={`inline-flex items-center gap-1 rounded-md px-2 py-0.5 font-medium ring-1 transition ${
                  commentRouting.willFresh
                    ? "bg-amber-500/12 text-amber-200 ring-amber-500/35 hover:bg-amber-500/20"
                    : "bg-emerald-500/12 text-emerald-200 ring-emerald-500/35 hover:bg-emerald-500/20"
                }`}
              >
                {commentRouting.willFresh ? (
                  <>
                    <Sparkles className="h-3 w-3" />
                    <span>新开会话</span>
                  </>
                ) : (
                  <>
                    <History className="h-3 w-3" />
                    <span>
                      续接会话 (第 {commentRouting.savedSession.turns} 轮)
                    </span>
                  </>
                )}
              </button>
            )}
          </div>
        ) : (
          <span className="text-zinc-500">
            当前未指派 Agent，可输入 @AgentName 随时唤醒执行
          </span>
        )}

        {commentRouting.willTrigger && (
          <span className="text-[10px] text-zinc-500">
            保持 {STATUS_META[issueStatus].label} 状态
          </span>
        )}
      </div>
    </form>
  );
});

interface IssuePeekProps {
  issue: Issue;
  workspaces?: WorkspaceEntry[];
  agents: AgentProfile[];
  runtimes: RuntimeInfo[];
  runs: AgentRun[];
  sessions: AgentSessionRecord[];
  presetLabels?: string[];
  variant?: "drawer" | "embedded";
  onClose: () => void;
  onUpdate: (req: UpdateIssueRequest) => Promise<void>;
  onDelete: (id: string) => Promise<void>;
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

export const IssuePeek = memo(function IssuePeek({
  issue,
  workspaces = [],
  agents,
  runtimes,
  runs,
  sessions,
  presetLabels,
  variant = "drawer",
  onClose,
  onUpdate,
  onDelete,
  onAddComment,
  onDispatchAgent,
  onCancelRun,
  onResumeWaitingRunNow,
}: IssuePeekProps) {
  const [titleDraft, setTitleDraft] = useState(issue.title);
  const [descDraft, setDescDraft] = useState(issue.description);
  const [descAttachmentError, setDescAttachmentError] = useState<string | null>(null);
  const [draggingDescImg, setDraggingDescImg] = useState(false);

  const [activeTab, setActiveTab] = useState<DetailTab>("thread");
  const [selectedLogRunId, setSelectedLogRunId] = useState<string | null>(null);
  const [selectedDiffFile, setSelectedDiffFile] = useState<string | null>(null);
  const [focusMode, setFocusMode] = useState(false);
  const [showInspector, setShowInspector] = useState(true);
  const [peekWidth, setPeekWidth] = useState<number>(loadInitialPeekWidth);
  const [resizing, setResizing] = useState(false);
  const [showCompactDetails, setShowCompactDetails] = useState(false);
  const [showLabelMenu, setShowLabelMenu] = useState(false);

  const [diffInfo, setDiffInfo] = useState<WorkspaceDiffInfo | null>(null);
  const [loadingDiff, setLoadingDiff] = useState(false);

  const issueRuns = useMemo(
    () => runs.filter((r) => r.issueId === issue.id),
    [runs, issue.id],
  );
  const activeRun = useMemo(
    () =>
      issueRuns.find(
        (r) => r.status === "running" || r.status === "waiting_quota",
      ) ?? null,
    [issueRuns],
  );

  // Union of all changed files touched across this Issue's runs (newest first)
  const issueChangedFiles = useMemo(() => {
    const seen = new Set<string>();
    const out: string[] = [];
    for (const r of issueRuns) {
      for (const f of r.changedFiles) {
        if (!seen.has(f)) {
          seen.add(f);
          out.push(f);
        }
      }
    }
    return out;
  }, [issueRuns]);

  const totalStderrCount = useMemo(() => {
    const latest = issueRuns[0];
    if (!latest) return 0;
    return latest.logs.filter((l) => l.stream === "stderr").length;
  }, [issueRuns]);

  const isEmbedded = variant === "embedded";
  const isSplitLayout = isEmbedded
    ? showInspector
    : focusMode || peekWidth >= SPLIT_LAYOUT_THRESHOLD;
  const isWideDrawer = peekWidth >= SPLIT_LAYOUT_THRESHOLD;

  useEffect(() => {
    try {
      localStorage.setItem(PEEK_WIDTH_KEY, String(Math.round(peekWidth)));
    } catch {
      // ignore
    }
  }, [peekWidth]);

  useEffect(() => {
    if (!resizing) return;
    const onMove = (e: MouseEvent) => {
      const maxW = Math.floor(window.innerWidth * 0.92);
      const next = Math.max(
        MIN_PEEK_WIDTH,
        Math.min(maxW, window.innerWidth - e.clientX),
      );
      setPeekWidth(next);
    };
    const onUp = () => setResizing(false);
    document.body.style.cursor = "col-resize";
    document.body.style.userSelect = "none";
    window.addEventListener("mousemove", onMove);
    window.addEventListener("mouseup", onUp);
    return () => {
      document.body.style.cursor = "";
      document.body.style.userSelect = "";
      window.removeEventListener("mousemove", onMove);
      window.removeEventListener("mouseup", onUp);
    };
  }, [resizing]);

  // Esc exits Focus Mode first, then closes drawer
  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.defaultPrevented) return;
      const tag = (e.target as HTMLElement | null)?.tagName;
      if (tag === "INPUT" || tag === "TEXTAREA" || tag === "SELECT") {
        (e.target as HTMLElement).blur();
        return;
      }
      if (focusMode) {
        setFocusMode(false);
      } else if (!isEmbedded) {
        onClose();
      }
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [focusMode, isEmbedded, onClose]);

  useEffect(() => {
    setTitleDraft(issue.title);
    setDescDraft(issue.description);
  }, [issue.id, issue.title, issue.description]);

  // On switching issues: auto-expand details only for fresh issues with no runs/comments yet
  useEffect(() => {
    setDescAttachmentError(null);
    setActiveTab("thread");
    setSelectedLogRunId(null);
    setSelectedDiffFile(null);
    setShowCompactDetails(
      issueRuns.length === 0 && issue.comments.length === 0,
    );
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [issue.id]);

  // Collapse compact details automatically when a run starts so output gets the viewport
  useEffect(() => {
    if (activeRun) {
      setShowCompactDetails(false);
      setSelectedLogRunId(activeRun.runId);
    }
  }, [activeRun?.runId]);

  const issueWorkspace = useMemo(
    () =>
      workspaces.find((w) => w.id === issue.workspaceId) ??
      workspaces[0] ??
      null,
    [workspaces, issue.workspaceId],
  );

  const compatibleAgents = useMemo(
    () => filterCompatibleAgents(agents, issueWorkspace),
    [agents, issueWorkspace],
  );

  const refreshDiff = useCallback(async () => {
    setLoadingDiff(true);
    try {
      const info = await adeApi.getWorkspaceDiff(issue.workspaceId);
      setDiffInfo(info);
    } finally {
      setLoadingDiff(false);
    }
  }, [issue.workspaceId]);

  useEffect(() => {
    setDiffInfo(null);
  }, [issue.workspaceId]);

  // Lazily load workspace diff when Diff tab is opened
  useEffect(() => {
    if (activeTab === "diff" && !diffInfo && !loadingDiff) {
      void refreshDiff();
    }
  }, [activeTab, diffInfo, loadingDiff, refreshDiff]);

  const toggleWide = () => {
    if (isWideDrawer) {
      setPeekWidth(DEFAULT_PEEK_WIDTH);
    } else {
      setPeekWidth(Math.min(1180, Math.floor(window.innerWidth * 0.88)));
    }
  };

  const agentMap = useMemo(
    () => new Map(agents.map((a) => [a.id, a])),
    [agents],
  );

  const assignedAgent = useMemo(
    () =>
      issue.assigneeType === "agent" && issue.assigneeId
        ? agentMap.get(issue.assigneeId) ?? null
        : null,
    [issue.assigneeType, issue.assigneeId, agentMap],
  );

  const assignedAgentSession = useMemo(
    () => findSavedSessionForAgent(issue.id, assignedAgent, sessions, issueWorkspace),
    [issue.id, assignedAgent, sessions, issueWorkspace],
  );

  const isAgentAvailable = (agent: AgentProfile) =>
    issueWorkspace?.target.kind === "ssh" ||
    Boolean(agent.ssh?.enabled && agent.ssh.host.trim()) ||
    agent.provider === "custom" ||
    runtimes.some((r) => r.provider === agent.provider && r.available);

  const commitTitle = () => {
    const trimmed = titleDraft.trim();
    if (trimmed && trimmed !== issue.title) {
      void onUpdate({ id: issue.id, title: trimmed });
    } else {
      setTitleDraft(issue.title);
    }
  };

  const commitDesc = () => {
    if (descDraft !== issue.description) {
      void onUpdate({ id: issue.id, description: descDraft });
    }
  };

  const handleAssigneeChange = (val: string) => {
    if (!val) {
      void onUpdate({
        id: issue.id,
        updateAssignee: true,
        assigneeType: null,
        assigneeId: null,
      });
    } else if (val === "human:developer") {
      void onUpdate({
        id: issue.id,
        updateAssignee: true,
        assigneeType: "human",
        assigneeId: "developer",
      });
    } else if (val.startsWith("agent:")) {
      void onUpdate({
        id: issue.id,
        updateAssignee: true,
        assigneeType: "agent",
        assigneeId: val.slice("agent:".length),
      });
    }
  };

  const toggleLabel = (label: string) => {
    const exists = issue.labels.includes(label);
    const next = exists
      ? issue.labels.filter((l) => l !== label)
      : [...issue.labels, label];
    void onUpdate({ id: issue.id, labels: next });
  };

  const isLiveSessionRun = (transport?: AgentRun["transport"]) =>
    transport === "acp" || transport === "codex_app_server";

  const canLiveSteer = Boolean(
    activeRun &&
      activeRun.status === "running" &&
      isLiveSessionRun(activeRun.transport) &&
      activeRun.phase !== "supervisor",
  );

  const handleUploadIssueFiles = async (files: File[]) => {
    if (files.length === 0) return;
    setDescAttachmentError(null);
    try {
      const saved = await uploadImageFiles(files);
      if (saved.length > 0) {
        const next = [...(issue.attachments ?? []), ...saved];
        await onUpdate({ id: issue.id, attachments: next });
      }
    } catch (err) {
      setDescAttachmentError(err instanceof Error ? err.message : String(err));
    }
  };

  const handleRemoveIssueAttachment = (attId: string) => {
    const next = (issue.attachments ?? []).filter((a) => a.id !== attId);
    void onUpdate({ id: issue.id, attachments: next });
  };

  const handleRetryRun = useCallback(
    (agentId: string, fresh: boolean) => {
      void onDispatchAgent(issue.id, agentId, null, fresh);
    },
    [onDispatchAgent, issue.id],
  );

  const handleOpenFileDiff = useCallback(
    (filePath: string) => {
      setSelectedDiffFile(filePath);
      setActiveTab("diff");
      if (!diffInfo) {
        void refreshDiff();
      }
    },
    [diffInfo, refreshDiff],
  );

  const handleInspectRunLogs = useCallback((runId: string) => {
    setSelectedLogRunId(runId);
    setActiveTab("logs");
  }, []);

  const handleSwitchToThread = useCallback(() => {
    setActiveTab("thread");
  }, []);

  const assigneeSelectValue =
    issue.assigneeType === "agent" && issue.assigneeId
      ? `agent:${issue.assigneeId}`
      : issue.assigneeType === "human"
        ? "human:developer"
        : "";

  const diffBadgeCount =
    issueChangedFiles.length || diffInfo?.changedFiles.length || 0;

  const hasDispatchedBefore = issueRuns.length > 0 || Boolean(assignedAgentSession);

  // State-aware primary action bar (shared between Split Sidebar and Compact Quick Bar)
  const renderPrimaryActions = (compact: boolean) => {
    const primarySize = compact
      ? "inline-flex items-center gap-1 rounded-lg px-2.5 py-1 text-[11px] font-semibold transition"
      : "flex flex-1 items-center justify-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-semibold transition";
    const secondarySize = compact
      ? "inline-flex items-center gap-1 rounded-lg bg-zinc-900 px-2 py-1 text-[11px] font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
      : "inline-flex items-center gap-1 rounded-lg bg-zinc-900 px-2.5 py-1.5 text-[11px] font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800";

    if (activeRun) {
      if (activeRun.status === "waiting_quota") {
        return (
          <>
            <button
              type="button"
              onClick={() => void onResumeWaitingRunNow(activeRun.runId)}
              title="跳过剩余冷却时间，立即唤醒并续跑"
              className={`${primarySize} bg-amber-500/20 text-amber-200 ring-1 ring-amber-500/45 hover:bg-amber-500/30`}
            >
              <Clock className={compact ? "h-3 w-3" : "h-3.5 w-3.5"} />
              {compact ? "立即重试" : "立即重试"}
            </button>
            <button
              type="button"
              onClick={() => void onCancelRun(activeRun.runId)}
              title="取消额度等待"
              className={secondarySize}
            >
              <Square className="h-2.5 w-2.5 fill-current" />
              {compact ? "取消" : "取消等待"}
            </button>
          </>
        );
      }
      return (
        <button
          type="button"
          onClick={() => void onCancelRun(activeRun.runId)}
          className={`${primarySize} bg-rose-500/20 text-rose-300 ring-1 ring-rose-500/40 hover:bg-rose-500/30`}
        >
          <Square className={compact ? "h-2.5 w-2.5 fill-current" : "h-3 w-3 fill-current"} />
          {compact ? "停止" : "停止 Agent"}
        </button>
      );
    }

    // 1. In Review -> Primary action is Approve & Move to Done; re-run is demoted to a quiet secondary button
    if (issue.status === "in_review") {
      return (
        <>
          <button
            type="button"
            onClick={() => void onUpdate({ id: issue.id, status: "done" })}
            title="验收通过并将状态移至 Done"
            className={`${primarySize} bg-emerald-500/20 text-emerald-200 ring-1 ring-emerald-500/45 hover:bg-emerald-500/30`}
          >
            <CheckCircle2 className={compact ? "h-3 w-3" : "h-3.5 w-3.5"} />
            {compact ? "通过 → Done" : "验收通过 → Done"}
          </button>
          {assignedAgent && (
            <button
              type="button"
              onClick={() => void onDispatchAgent(issue.id, assignedAgent.id)}
              title={
                assignedAgentSession
                  ? `续接已有会话再次运行 ${assignedAgent.name}（如需提修改意见，直接发评论更方便）`
                  : `重新运行 ${assignedAgent.name}`
              }
              className={secondarySize}
            >
              <RotateCcw className="h-3 w-3" />
              {assignedAgentSession ? "续接" : "重跑"}
            </button>
          )}
        </>
      );
    }

    // 2. Done / Cancelled -> No loud blue dispatch CTA; offer Archive/Restore + quiet Re-run
    if (issue.status === "done" || issue.status === "cancelled") {
      return (
        <>
          <button
            type="button"
            onClick={() =>
              void onUpdate({ id: issue.id, archived: !issue.archived })
            }
            className={`${primarySize} bg-zinc-800 text-zinc-200 ring-1 ring-zinc-700 hover:bg-zinc-700`}
          >
            {issue.archived ? (
              <>
                <ArchiveRestore className="h-3.5 w-3.5" />
                {compact ? "恢复" : "恢复到看板"}
              </>
            ) : (
              <>
                <Archive className="h-3.5 w-3.5" />
                {compact ? "归档" : "归档此 Issue"}
              </>
            )}
          </button>
          {assignedAgent && (
            <button
              type="button"
              onClick={() => void onDispatchAgent(issue.id, assignedAgent.id)}
              title={`重新触发 ${assignedAgent.name} 执行`}
              className={secondarySize}
            >
              <RotateCcw className="h-3 w-3" />
              {compact ? "重跑" : "重新运行"}
            </button>
          )}
        </>
      );
    }

    // 3. Already ran before (In Progress / Blocked / Todo with history) -> Soft Resume / Re-run
    if (hasDispatchedBefore) {
      return (
        <>
          <button
            type="button"
            disabled={!assignedAgent}
            onClick={() =>
              assignedAgent && void onDispatchAgent(issue.id, assignedAgent.id)
            }
            className={`${primarySize} bg-sky-500/20 text-sky-200 ring-1 ring-sky-500/40 hover:bg-sky-500/30 disabled:cursor-not-allowed disabled:bg-zinc-800 disabled:text-zinc-500 disabled:ring-0`}
          >
            <RotateCcw className={compact ? "h-3 w-3" : "h-3.5 w-3.5"} />
            {assignedAgent
              ? compact
                ? assignedAgentSession
                  ? "续接"
                  : "重跑"
                : assignedAgentSession
                  ? `续接 ${assignedAgent.name}`
                  : `再次运行 ${assignedAgent.name}`
              : "先指派 Agent"}
          </button>
          {!compact && assignedAgent && assignedAgentSession && (
            <button
              type="button"
              onClick={() =>
                void onDispatchAgent(issue.id, assignedAgent.id, null, true)
              }
              title="忽略旧会话，开启全新 CLI 会话执行"
              className={secondarySize}
            >
              新会话
            </button>
          )}
        </>
      );
    }

    // 4. Fresh, never-dispatched Issue -> Bright Primary Dispatch CTA
    return (
      <>
        <button
          type="button"
          disabled={!assignedAgent}
          onClick={() =>
            assignedAgent && void onDispatchAgent(issue.id, assignedAgent.id)
          }
          className={`${primarySize} bg-sky-500 text-zinc-950 hover:bg-sky-400 disabled:cursor-not-allowed disabled:bg-zinc-800 disabled:text-zinc-500`}
        >
          <Play className={compact ? "h-3 w-3 fill-current" : "h-3.5 w-3.5 fill-current"} />
          {assignedAgent
            ? compact
              ? "派发"
              : `派发 ${assignedAgent.name}`
            : compact
              ? "派发"
              : "先指派 Agent"}
        </button>
      </>
    );
  };

  // Shared Inspector Fields (rendered inside Right Sidebar in Split/Focus mode OR inside Collapsible Drawer in Compact mode)
  const renderInspectorFields = (stacked: boolean) => (
    <div className="space-y-3">
      {stacked && (
        <>
          {/* Editable Title */}
          <input
            type="text"
            value={titleDraft}
            onChange={(e) => setTitleDraft(e.target.value)}
            onBlur={commitTitle}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
            }}
            className="w-full rounded-lg border border-transparent bg-transparent px-1 py-0.5 text-sm font-semibold text-zinc-100 outline-none transition hover:border-zinc-800 focus:border-sky-500/60 focus:bg-zinc-900/60"
          />

          {/* Primary Actions (State-Aware) */}
          <div className="flex flex-wrap items-center gap-1.5">
            {renderPrimaryActions(false)}
          </div>
        </>
      )}

      {/* Property Grid */}
      <div className={stacked ? "space-y-2" : "grid grid-cols-2 gap-2"}>
        {stacked && (
          <label className="block space-y-1">
            <span className="text-[10.5px] text-zinc-500">状态</span>
            <select
              value={issue.status}
              onChange={(e) =>
                void onUpdate({
                  id: issue.id,
                  status: e.target.value as IssueStatus,
                })
              }
              className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs font-medium text-zinc-200 outline-none focus:border-sky-500"
            >
              {BUILT_IN_STATUS_ORDER.map((s) => (
                <option key={s} value={s}>
                  {STATUS_META[s].label} · {STATUS_META[s].zhLabel}
                </option>
              ))}
            </select>
          </label>
        )}

        {workspaces.length > 0 && (
          <label className="block space-y-1">
            <span className="text-[10.5px] text-zinc-500">归属项目</span>
            <select
              value={issue.workspaceId ?? workspaces[0]?.id ?? ""}
              onChange={(e) =>
                void onUpdate({
                  id: issue.id,
                  workspaceId: e.target.value,
                })
              }
              className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs font-medium text-zinc-200 outline-none focus:border-sky-500"
            >
              {workspaces.map((w) => (
                <option key={w.id} value={w.id}>
                  {w.target.kind === "codex_cloud"
                    ? "☁ "
                    : w.target.kind === "ssh"
                      ? "🖥 "
                      : "📁 "}
                  {w.name} ({workspaceKindLabel(w.target.kind)})
                </option>
              ))}
            </select>
          </label>
        )}

        {stacked && (
          <label className="block space-y-1">
            <span className="text-[10.5px] text-zinc-500">负责人</span>
            <select
              value={assigneeSelectValue}
              onChange={(e) => handleAssigneeChange(e.target.value)}
              className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs font-medium text-zinc-200 outline-none focus:border-sky-500"
            >
              <option value="">未指派</option>
              <option value="human:developer">👤 Developer</option>
              {compatibleAgents.map((a) => (
                <option key={a.id} value={`agent:${a.id}`}>
                  🤖 {a.name}
                  {issueWorkspace?.target.kind === "ssh"
                    ? " (SSH)"
                    : issueWorkspace?.target.kind === "codex_cloud"
                      ? " (Cloud)"
                      : isAgentAvailable(a)
                        ? ""
                        : " (离线)"}
                </option>
              ))}
            </select>
          </label>
        )}

        <label className="block space-y-1">
          <span className="text-[10.5px] text-zinc-500">优先级</span>
          <select
            value={issue.priority}
            onChange={(e) =>
              void onUpdate({
                id: issue.id,
                priority: e.target.value as IssuePriority,
              })
            }
            className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
          >
            {PRIORITY_ORDER.map((p) => (
              <option key={p} value={p}>
                {PRIORITY_META[p].zhLabel}
              </option>
            ))}
          </select>
        </label>

        <label className="block space-y-1">
          <span className="text-[10.5px] text-zinc-500">监控验收</span>
          <select
            value={issue.supervisorAgentId ?? ""}
            onChange={(e) =>
              void onUpdate({
                id: issue.id,
                updateSupervisor: true,
                supervisorAgentId: e.target.value || null,
              })
            }
            className={`w-full rounded-lg border px-2.5 py-1.5 text-xs font-medium outline-none transition ${
              issue.supervisorAgentId
                ? "border-violet-500/45 bg-violet-500/12 text-violet-200"
                : "border-zinc-800 bg-zinc-900 text-zinc-300"
            }`}
          >
            <option value="">👤 人工（手动）</option>
            {compatibleAgents.map((a) => (
              <option key={a.id} value={a.id}>
                🤖 {a.name}
              </option>
            ))}
          </select>
        </label>
      </div>

      {/* Labels */}
      <div className="space-y-1.5">
        <span className="text-[10.5px] text-zinc-500">标签</span>
        <div className="flex flex-wrap items-center gap-1.5">
          {issue.labels.map((label) => (
            <button
              key={label}
              type="button"
              onClick={() => toggleLabel(label)}
              title="点击移除标签"
              className={`rounded-md px-2 py-0.5 text-[11px] font-medium transition hover:opacity-80 ${labelChipStyle(label)}`}
            >
              {label} ×
            </button>
          ))}
          <button
            type="button"
            onClick={() => setShowLabelMenu((v) => !v)}
            className="rounded-md bg-zinc-900 px-2 py-0.5 text-[11px] text-zinc-400 ring-1 ring-zinc-800 transition hover:text-zinc-200"
          >
            + 标签
          </button>
          {showLabelMenu && (
            <div className="mt-1 flex w-full flex-wrap gap-1 rounded-xl border border-zinc-800 bg-zinc-900/90 p-2">
              {(presetLabels && presetLabels.length > 0 ? presetLabels : PRESET_LABELS).map((l) => {
                const active = issue.labels.includes(l);
                return (
                  <button
                    key={l}
                    type="button"
                    onClick={() => toggleLabel(l)}
                    className={`rounded px-2 py-0.5 text-[10px] font-medium ${
                      active
                        ? `${labelChipStyle(l)} ring-1 ring-sky-400`
                        : "bg-zinc-950 text-zinc-400 hover:text-zinc-200"
                    }`}
                  >
                    {l}
                  </button>
                );
              })}
            </div>
          )}
        </div>
      </div>

      {/* Task Description & Issue Image Attachments */}
      <div
        className={`space-y-2 rounded-xl border p-2 transition ${
          draggingDescImg
            ? "border-sky-500 bg-sky-500/5"
            : "border-zinc-800/80 bg-zinc-900/60"
        }`}
        onDragOver={(e) => {
          e.preventDefault();
          setDraggingDescImg(true);
        }}
        onDragLeave={() => setDraggingDescImg(false)}
        onDrop={(e) => {
          e.preventDefault();
          setDraggingDescImg(false);
          void handleUploadIssueFiles(extractDroppedImages(e));
        }}
      >
        <div className="flex items-center justify-between gap-2 px-1">
          <span className="text-[10.5px] text-zinc-500">
            任务描述 / Prompt 上下文
          </span>
          <ImagePickButton
            label="配图"
            onUploaded={(saved) => {
              const next = [...(issue.attachments ?? []), ...saved];
              void onUpdate({ id: issue.id, attachments: next });
            }}
            onError={setDescAttachmentError}
          />
        </div>
        {descAttachmentError && (
          <p className="px-1 text-[11px] text-rose-400">
            {descAttachmentError}
          </p>
        )}
        <textarea
          rows={stacked ? 6 : 3}
          value={descDraft}
          onChange={(e) => setDescDraft(e.target.value)}
          onBlur={commitDesc}
          onPaste={(e) => {
            const imgs = extractClipboardImages(e);
            if (imgs.length > 0) {
              e.preventDefault();
              void handleUploadIssueFiles(imgs);
            }
          }}
          placeholder="补充需求细节、代码路径、验收条件（支持 Ctrl+V 粘贴截图或拖拽图片）..."
          className="w-full resize-y bg-transparent px-1 py-0.5 text-xs leading-relaxed text-zinc-200 placeholder-zinc-600 outline-none"
        />
        {(issue.attachments?.length ?? 0) > 0 && (
          <div className="border-t border-zinc-800/70 px-1 pt-2">
            <AttachmentThumbnails
              attachments={issue.attachments ?? []}
              onRemove={handleRemoveIssueAttachment}
              compact
            />
          </div>
        )}
      </div>

      {/* Quick Changed Files Shortcut in Split Sidebar */}
      {stacked && issueChangedFiles.length > 0 && (
        <div className="space-y-1.5 border-t border-zinc-800/70 pt-3">
          <div className="flex items-center justify-between text-[10.5px] text-zinc-500">
            <span>本 Issue 修改的文件 ({issueChangedFiles.length})</span>
            <button
              type="button"
              onClick={() => setActiveTab("diff")}
              className="text-emerald-400 hover:underline"
            >
              全部 Diff
            </button>
          </div>
          <div className="space-y-1">
            {issueChangedFiles.slice(0, 10).map((f) => (
              <button
                key={f}
                type="button"
                onClick={() => handleOpenFileDiff(f)}
                title={f}
                className="flex w-full items-center gap-1.5 rounded-md bg-zinc-900/70 px-2 py-1 text-left font-mono text-[10.5px] text-emerald-300 transition hover:bg-emerald-500/15"
              >
                <FileCode2 className="h-3 w-3 shrink-0 text-emerald-400" />
                <span className="truncate">{f}</span>
              </button>
            ))}
          </div>
        </div>
      )}
    </div>
  );

  const shellContent = (
    <aside
      style={focusMode || isEmbedded ? undefined : { width: `${peekWidth}px` }}
      className={
        focusMode
          ? "relative flex h-full w-full flex-col overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-950 shadow-2xl"
          : isEmbedded
            ? "relative flex h-full min-w-0 flex-1 flex-col overflow-hidden bg-zinc-950"
            : "relative flex h-full max-w-[92vw] shrink-0 flex-col border-l border-zinc-800/90 bg-zinc-950 shadow-2xl"
      }
      onClick={(e) => e.stopPropagation()}
    >
      {/* Left Edge Drag-to-Resize Handle (Drawer Mode) */}
      {!focusMode && !isEmbedded && (
        <div
          onMouseDown={(e) => {
            e.preventDefault();
            setResizing(true);
          }}
          title="拖拽边缘调节宽度（拉宽至 920px 以上自动切换左右双栏）"
          className={`group absolute inset-y-0 -left-1 z-20 w-2.5 cursor-col-resize ${
            resizing ? "bg-sky-500/40" : "hover:bg-sky-500/25"
          }`}
        />
      )}

      {/* Slim Sticky Header */}
      <div className="flex items-center justify-between gap-2 border-b border-zinc-800/80 px-4 py-2.5">
        <div className="flex min-w-0 items-center gap-2">
          <StatusIcon status={issue.status} className="h-4 w-4 shrink-0" />
          <span className="font-mono text-xs font-semibold text-zinc-200">
            {issue.identifier}
          </span>
          {isSplitLayout && (
            <span className="hidden truncate text-xs text-zinc-400 sm:inline">
              — {issue.title}
            </span>
          )}
          {issue.archived && (
            <span className="inline-flex shrink-0 items-center gap-1 rounded-full bg-amber-500/15 px-2 py-0.5 text-[10px] font-medium text-amber-300 ring-1 ring-amber-500/35">
              <Archive className="h-2.5 w-2.5" />
              已归档
            </span>
          )}
          {activeRun && (
            <span className="inline-flex shrink-0 items-center gap-1.5 rounded-full bg-sky-500/15 px-2.5 py-0.5 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35">
              <Loader2 className="h-3 w-3 animate-spin" />
              <span className="ade-shimmer-text font-medium">
                {activeRun.agentName} 执行中
              </span>
              {isLiveSessionRun(activeRun.transport) && (
                <span className="inline-flex items-center gap-0.5 rounded bg-amber-500/20 px-1 py-0.2 text-[9.5px] font-semibold text-amber-300">
                  <Zap className="h-2.5 w-2.5" />
                  {activeRun.transport === "codex_app_server"
                    ? "AppServer"
                    : "ACP"}
                </span>
              )}
              {activeRun.transport === "codex_cloud" && (
                <span className="inline-flex items-center gap-0.5 rounded bg-indigo-500/20 px-1 py-0.2 text-[9.5px] font-semibold text-indigo-300">
                  <Cloud className="h-2.5 w-2.5" />
                  Cloud
                </span>
              )}
              <LiveElapsed
                startedAtMs={activeRun.startedAtMs}
                endedAtMs={activeRun.endedAtMs}
                active
                className="font-mono text-[10px] text-sky-400"
              />
            </span>
          )}
        </div>

        <div className="flex shrink-0 items-center gap-1">
          {isEmbedded ? (
            <button
              type="button"
              onClick={() => setShowInspector((v) => !v)}
              title={showInspector ? "收起右侧属性面板" : "展开右侧属性面板"}
              className={`flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                showInspector
                  ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                  : "text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
              }`}
            >
              <PanelRight className="h-3.5 w-3.5" />
              <span>属性</span>
            </button>
          ) : (
            <>
              <button
                type="button"
                onClick={() => setFocusMode((v) => !v)}
                title={
                  focusMode
                    ? "退出全屏专注模式 (Esc)"
                    : "全屏双栏专注模式（左侧对话/Diff/日志 + 输入框，右侧属性与任务详情）"
                }
                className={`flex h-7 items-center gap-1 rounded-md px-2 text-[11px] font-medium transition ${
                  focusMode
                    ? "bg-sky-500/20 text-sky-200 ring-1 ring-sky-500/40"
                    : "text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
                }`}
              >
                {focusMode ? (
                  <>
                    <Minimize2 className="h-3.5 w-3.5" />
                    <span>退出专注</span>
                  </>
                ) : (
                  <>
                    <Expand className="h-3.5 w-3.5" />
                    <span>专注</span>
                  </>
                )}
              </button>

              {!focusMode && (
                <button
                  type="button"
                  onClick={toggleWide}
                  title={
                    isWideDrawer
                      ? "切回紧凑抽屉宽度"
                      : "拓宽为左右双栏布局"
                  }
                  className="flex h-7 items-center gap-1 rounded-md px-2 text-[11px] text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100"
                >
                  {isWideDrawer ? (
                    <>
                      <Minimize2 className="h-3.5 w-3.5" />
                      <span>窄屏</span>
                    </>
                  ) : (
                    <>
                      <Maximize2 className="h-3.5 w-3.5" />
                      <span>双栏</span>
                    </>
                  )}
                </button>
              )}
            </>
          )}

          <button
            type="button"
            onClick={() =>
              void onUpdate({ id: issue.id, archived: !issue.archived })
            }
            title={issue.archived ? "恢复到看板" : "归档 Issue"}
            className={`flex h-7 items-center gap-1 rounded-md px-2 text-[11px] transition ${
              issue.archived
                ? "bg-amber-500/15 text-amber-300 hover:bg-amber-500/25"
                : "text-zinc-400 hover:bg-zinc-800 hover:text-zinc-100"
            }`}
          >
            {issue.archived ? (
              <ArchiveRestore className="h-3.5 w-3.5" />
            ) : (
              <Archive className="h-3.5 w-3.5" />
            )}
          </button>
          <button
            type="button"
            onClick={() => {
              if (window.confirm(`确定删除 ${issue.identifier} 吗？`)) {
                void onDelete(issue.id);
              }
            }}
            title="删除 Issue"
            className="flex h-7 w-7 items-center justify-center rounded-md text-zinc-500 transition hover:bg-rose-500/15 hover:text-rose-300"
          >
            <Trash2 className="h-3.5 w-3.5" />
          </button>
          {!isEmbedded && (
            <button
              type="button"
              onClick={() => {
                setFocusMode(false);
                onClose();
              }}
              title="关闭详情 (Esc)"
              className="flex h-7 w-7 items-center justify-center rounded-md text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100"
            >
              <X className="h-4 w-4" />
            </button>
          )}
        </div>
      </div>

      {/* Compact-Mode Quick Bar + Collapsible Details Accordion */}
      {!isSplitLayout && (
        <div className="border-b border-zinc-800/80 bg-zinc-950/95 px-4 py-2.5 space-y-2">
          <input
            type="text"
            value={titleDraft}
            onChange={(e) => setTitleDraft(e.target.value)}
            onBlur={commitTitle}
            onKeyDown={(e) => {
              if (e.key === "Enter") e.currentTarget.blur();
            }}
            className="w-full rounded-lg border border-transparent bg-transparent px-1 py-0.5 text-sm font-semibold text-zinc-100 outline-none transition hover:border-zinc-800 focus:border-sky-500/60 focus:bg-zinc-900/60"
          />

          <div className="flex flex-wrap items-center gap-1.5">
            <select
              value={issue.status}
              onChange={(e) =>
                void onUpdate({
                  id: issue.id,
                  status: e.target.value as IssueStatus,
                })
              }
              className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-[11px] font-medium text-zinc-200 outline-none focus:border-sky-500"
            >
              {BUILT_IN_STATUS_ORDER.map((s) => (
                <option key={s} value={s}>
                  {STATUS_META[s].label}
                </option>
              ))}
            </select>

            {issueWorkspace && (
              <span
                className={`inline-flex max-w-36 items-center gap-1 truncate rounded-lg px-2 py-1 text-[11px] font-medium ring-1 ${getWorkspaceColorMeta(issueWorkspace.color).pill}`}
                title={`归属项目: ${issueWorkspace.name} (${workspaceKindLabel(issueWorkspace.target.kind)})`}
              >
                <span
                  className={`h-1.5 w-1.5 shrink-0 rounded-full ${getWorkspaceColorMeta(issueWorkspace.color).dot}`}
                />
                <span className="truncate">{issueWorkspace.name}</span>
              </span>
            )}

            <select
              value={assigneeSelectValue}
              onChange={(e) => handleAssigneeChange(e.target.value)}
              className="max-w-44 rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1 text-[11px] font-medium text-zinc-200 outline-none focus:border-sky-500"
            >
              <option value="">未指派</option>
              <option value="human:developer">👤 Developer</option>
              {compatibleAgents.map((a) => (
                <option key={a.id} value={`agent:${a.id}`}>
                  🤖 {a.name}
                  {issueWorkspace?.target.kind === "ssh"
                    ? " (SSH)"
                    : issueWorkspace?.target.kind === "codex_cloud"
                      ? " (Cloud)"
                      : isAgentAvailable(a)
                        ? ""
                        : " (离线)"}
                </option>
              ))}
            </select>

            {renderPrimaryActions(true)}

            <button
              type="button"
              onClick={() => setShowCompactDetails((v) => !v)}
              className={`ml-auto inline-flex items-center gap-1 rounded-lg px-2 py-1 text-[11px] font-medium transition ${
                showCompactDetails
                  ? "bg-zinc-800 text-zinc-100"
                  : "bg-zinc-900 text-zinc-400 ring-1 ring-zinc-800 hover:text-zinc-200"
              }`}
            >
              <SlidersHorizontal className="h-3 w-3" />
              详情
              {showCompactDetails ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
            </button>
          </div>

          {showCompactDetails && (
            <div className="max-h-[42vh] overflow-y-auto rounded-xl border border-zinc-800/80 bg-zinc-900/40 p-3">
              {renderInspectorFields(false)}
            </div>
          )}
        </div>
      )}

      {/* Main Content Area: Single-Column (Compact) or Adaptive Two-Column (Wide / Focus) */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        {/* Left Primary Execution Stage */}
        <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden">
          {/* Segmented View Tabs */}
          <div className="flex items-center justify-between gap-2 border-b border-zinc-800/80 bg-zinc-950 px-4 py-1.5">
            <div className="inline-flex rounded-lg border border-zinc-800/90 bg-zinc-900/70 p-0.5 text-[11px]">
              <button
                type="button"
                onClick={() => setActiveTab("thread")}
                className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                  activeTab === "thread"
                    ? "bg-zinc-800 text-zinc-100 shadow-xs"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                <MessageSquare className="h-3.5 w-3.5 text-sky-400" />
                对话与执行
                {issueRuns.length > 0 && (
                  <span className="rounded bg-zinc-950 px-1.5 py-0.2 font-mono text-[9.5px] text-zinc-400">
                    {issueRuns.length}
                  </span>
                )}
              </button>

              <button
                type="button"
                onClick={() => setActiveTab("diff")}
                className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                  activeTab === "diff"
                    ? "bg-zinc-800 text-zinc-100 shadow-xs"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                <GitBranch className="h-3.5 w-3.5 text-emerald-400" />
                代码 Diff
                {diffBadgeCount > 0 && (
                  <span className="rounded bg-emerald-500/20 px-1.5 py-0.2 font-mono text-[9.5px] text-emerald-300">
                    {diffBadgeCount}
                  </span>
                )}
              </button>

              <button
                type="button"
                onClick={() => setActiveTab("logs")}
                className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                  activeTab === "logs"
                    ? "bg-zinc-800 text-zinc-100 shadow-xs"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                <Terminal className="h-3.5 w-3.5 text-amber-400" />
                原始日志
                {totalStderrCount > 0 && (
                  <span className="rounded bg-rose-500/20 px-1.5 py-0.2 font-mono text-[9.5px] text-rose-300">
                    {totalStderrCount} err
                  </span>
                )}
              </button>
            </div>

            {issue.description.trim() && !isSplitLayout && !showCompactDetails && (
              <button
                type="button"
                onClick={() => setShowCompactDetails(true)}
                title={issue.description}
                className="hidden max-w-44 truncate text-[10.5px] text-zinc-500 hover:text-zinc-300 sm:inline"
              >
                任务: {issue.description}
              </button>
            )}
          </div>

          {/* Active Tab Surface (Exactly ONE scroll container — zero scroll fight!) */}
          {activeTab === "thread" ? (
            <IssueThread
              issue={issue}
              issueRuns={issueRuns}
              agentMap={agentMap}
              hasActiveRun={Boolean(activeRun)}
              onRetryRun={handleRetryRun}
              onResumeWaitingRunNow={onResumeWaitingRunNow}
              onCancelRun={onCancelRun}
              onOpenFileDiff={handleOpenFileDiff}
              onInspectRunLogs={handleInspectRunLogs}
            />
          ) : activeTab === "diff" ? (
            <IssueDiffView
              workspaceId={issue.workspaceId}
              diffInfo={diffInfo}
              loading={loadingDiff}
              issueChangedFiles={issueChangedFiles}
              selectedFile={selectedDiffFile}
              onSelectFile={setSelectedDiffFile}
              onRefresh={refreshDiff}
            />
          ) : (
            <IssueLogsView
              runs={issueRuns}
              selectedRunId={selectedLogRunId}
              onSelectRunId={setSelectedLogRunId}
            />
          )}

          {/* Always-Ready Sticky Bottom Composer (Isolated memo component so typing never re-renders IssueThread!) */}
          <IssueComposer
            issueId={issue.id}
            issueStatus={issue.status}
            issueWorkspace={issueWorkspace}
            agents={compatibleAgents}
            assignedAgent={assignedAgent}
            sessions={sessions}
            activeRunId={activeRun?.runId ?? null}
            activeRunAgentName={activeRun?.agentName ?? null}
            activeRunTransport={activeRun?.transport}
            canLiveSteer={canLiveSteer}
            onAddComment={onAddComment}
            onSwitchToThread={handleSwitchToThread}
          />
        </div>

        {/* Right Fixed Inspector Column (Wide Drawer >=920px OR Fullscreen Focus Mode) */}
        {isSplitLayout && (
          <div className="min-h-0 w-[310px] shrink-0 overflow-y-auto border-l border-zinc-800/80 bg-zinc-950/90 p-4 xl:w-[340px]">
            {renderInspectorFields(true)}
          </div>
        )}
      </div>
    </aside>
  );

  if (focusMode) {
    return (
      <div
        className="fixed inset-0 z-50 flex items-center justify-center bg-black/75 p-3 backdrop-blur-xs md:p-5"
        onClick={() => setFocusMode(false)}
      >
        <div className="h-full w-full max-w-[1440px]">{shellContent}</div>
      </div>
    );
  }

  return shellContent;
});
