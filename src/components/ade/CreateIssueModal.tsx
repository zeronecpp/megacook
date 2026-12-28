import { useEffect, useMemo, useState } from "react";
import { Bot, Play, Plus, User, X } from "lucide-react";
import type {
  AgentProfile,
  CreateIssueRequest,
  ImageAttachment,
  IssuePriority,
  IssueStatus,
  RuntimeInfo,
  WorkspaceEntry,
} from "../../types";
import {
  filterCompatibleAgents,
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
import {
  AttachmentThumbnails,
  ImagePickButton,
  extractClipboardImages,
  extractDroppedImages,
  uploadImageFiles,
} from "./ImageAttachments";

interface CreateIssueModalProps {
  agents: AgentProfile[];
  runtimes: RuntimeInfo[];
  workspaces: WorkspaceEntry[];
  presetLabels?: string[];
  defaults?: {
    workspaceId?: string | null;
    status?: IssueStatus;
    priority?: IssuePriority;
    assigneeType?: "human" | "agent" | null;
    assigneeId?: string | null;
  };
  onClose: () => void;
  onCreate: (request: CreateIssueRequest) => Promise<void>;
}

const LAST_WORKSPACE_KEY = "megacook.lastCreateWorkspaceId";

export function CreateIssueModal({
  agents,
  runtimes,
  workspaces,
  presetLabels,
  defaults,
  onClose,
  onCreate,
}: CreateIssueModalProps) {
  const effectiveLabels = presetLabels && presetLabels.length > 0 ? presetLabels : PRESET_LABELS;
  const [workspaceId, setWorkspaceId] = useState<string>(() => {
    if (defaults?.workspaceId && workspaces.some((w) => w.id === defaults.workspaceId)) {
      return defaults.workspaceId;
    }
    try {
      const saved = window.localStorage.getItem(LAST_WORKSPACE_KEY);
      if (saved && workspaces.some((w) => w.id === saved)) return saved;
    } catch {
      // ignore
    }
    return workspaces[0]?.id ?? "";
  });
  const selectedWorkspace = useMemo(
    () => workspaces.find((w) => w.id === workspaceId) ?? workspaces[0] ?? null,
    [workspaces, workspaceId],
  );
  const compatibleAgents = useMemo(
    () => filterCompatibleAgents(agents, selectedWorkspace),
    [agents, selectedWorkspace],
  );

  const [title, setTitle] = useState("");
  const [description, setDescription] = useState("");
  const [status, setStatus] = useState<IssueStatus>(defaults?.status ?? "todo");
  const [priority, setPriority] = useState<IssuePriority>(
    defaults?.priority ?? "medium",
  );
  const [assigneeValue, setAssigneeValue] = useState<string>(() => {
    if (defaults?.assigneeType === "agent" && defaults.assigneeId) {
      return `agent:${defaults.assigneeId}`;
    }
    if (defaults?.assigneeType === "human") return "human:developer";
    return compatibleAgents[0] ? `agent:${compatibleAgents[0].id}` : "";
  });

  useEffect(() => {
    if (assigneeValue.startsWith("agent:")) {
      const aid = assigneeValue.slice("agent:".length);
      if (!compatibleAgents.some((a) => a.id === aid)) {
        setAssigneeValue(
          compatibleAgents[0] ? `agent:${compatibleAgents[0].id}` : "",
        );
      }
    }
  }, [compatibleAgents, assigneeValue]);
  const [selectedLabels, setSelectedLabels] = useState<string[]>([]);
  const [customLabel, setCustomLabel] = useState("");
  const [supervisorAgentId, setSupervisorAgentId] = useState<string>("");
  const [attachments, setAttachments] = useState<ImageAttachment[]>([]);
  const [attachmentError, setAttachmentError] = useState<string | null>(null);
  const [draggingFiles, setDraggingFiles] = useState(false);
  const [autoDispatch, setAutoDispatch] = useState(false);
  const [submitting, setSubmitting] = useState(false);

  const handleUploadFiles = async (files: File[]) => {
    if (files.length === 0) return;
    setAttachmentError(null);
    try {
      const saved = await uploadImageFiles(files);
      if (saved.length > 0) {
        setAttachments((prev) => [...prev, ...saved]);
      }
    } catch (err) {
      setAttachmentError(err instanceof Error ? err.message : String(err));
    }
  };

  const isAgentSelected = assigneeValue.startsWith("agent:");
  const canAutoDispatch =
    isAgentSelected &&
    (status === "todo" || status === "in_progress" || status === "in_review");

  const toggleLabel = (label: string) => {
    setSelectedLabels((prev) =>
      prev.includes(label) ? prev.filter((l) => l !== label) : [...prev, label],
    );
  };

  const addCustomLabel = () => {
    const clean = customLabel.trim();
    if (!clean) return;
    if (!selectedLabels.includes(clean)) {
      setSelectedLabels((prev) => [...prev, clean]);
    }
    setCustomLabel("");
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!title.trim()) return;
    setSubmitting(true);
    try {
      let assigneeType: "human" | "agent" | null = null;
      let assigneeId: string | null = null;
      if (assigneeValue.startsWith("agent:")) {
        assigneeType = "agent";
        assigneeId = assigneeValue.slice("agent:".length);
      } else if (assigneeValue === "human:developer") {
        assigneeType = "human";
        assigneeId = "developer";
      }
      if (workspaceId) {
        try {
          window.localStorage.setItem(LAST_WORKSPACE_KEY, workspaceId);
        } catch {
          // ignore
        }
      }
      await onCreate({
        title: title.trim(),
        workspaceId: workspaceId || null,
        description: description.trim(),
        status,
        priority,
        assigneeType,
        assigneeId,
        labels: selectedLabels,
        supervisorAgentId: supervisorAgentId || null,
        attachments,
        autoDispatch: autoDispatch && canAutoDispatch,
      });
      onClose();
    } finally {
      setSubmitting(false);
    }
  };

  const isRuntimeAvailable = (provider: AgentProfile["provider"]) =>
    provider === "custom" ||
    runtimes.some((r) => r.provider === provider && r.available);

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
      <form
        onSubmit={handleSubmit}
        onPaste={(e) => {
          const imgs = extractClipboardImages(e);
          if (imgs.length > 0) {
            e.preventDefault();
            void handleUploadFiles(imgs);
          }
        }}
        className="w-full max-w-xl rounded-2xl border border-zinc-800 bg-zinc-950 p-5 shadow-2xl"
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">
              新建 ADE Issue
            </h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              用清晰的目标与验收标准描述工作项，指派给 Agent 后可直接驱动本地 CLI 执行
            </p>
          </div>
          <button
            type="button"
            onClick={onClose}
            className="rounded-md p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
          >
            <X className="h-4 w-4" />
          </button>
        </div>

        <div className="mt-4 space-y-3.5">
          {/* Title */}
          <div>
            <input
              type="text"
              autoFocus
              required
              value={title}
              onChange={(e) => setTitle(e.target.value)}
              placeholder="Issue 标题，例如：修复技能冷却同步在断线重连后的偏差"
              className="w-full rounded-xl border border-zinc-800 bg-zinc-900 px-3.5 py-2.5 text-sm font-medium text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-500"
            />
          </div>

          {/* Description & Image Attachments */}
          <div
            className={`space-y-2 rounded-xl border p-2 transition ${
              draggingFiles
                ? "border-sky-500 bg-sky-500/5"
                : "border-zinc-800 bg-zinc-900"
            }`}
            onDragOver={(e) => {
              e.preventDefault();
              setDraggingFiles(true);
            }}
            onDragLeave={() => setDraggingFiles(false)}
            onDrop={(e) => {
              e.preventDefault();
              setDraggingFiles(false);
              void handleUploadFiles(extractDroppedImages(e));
            }}
          >
            <textarea
              rows={4}
              value={description}
              onChange={(e) => setDescription(e.target.value)}
              placeholder="背景上下文、涉及文件路径、期望行为与验收标准（可直接 Ctrl+V 粘贴截图或拖拽图片，将自动传给 Agent）..."
              className="w-full resize-none bg-transparent px-1.5 py-0.5 text-xs leading-relaxed text-zinc-200 placeholder-zinc-500 outline-none"
            />
            {attachments.length > 0 && (
              <div className="px-1.5">
                <AttachmentThumbnails
                  attachments={attachments}
                  onRemove={(id) =>
                    setAttachments((prev) => prev.filter((a) => a.id !== id))
                  }
                />
              </div>
            )}
            <div className="flex items-center justify-between gap-2 border-t border-zinc-800/80 px-1.5 pt-1.5">
              <ImagePickButton
                label="添加图片"
                onUploaded={(saved) =>
                  setAttachments((prev) => [...prev, ...saved])
                }
                onError={setAttachmentError}
              />
              <span className="text-[10.5px] text-zinc-500">
                支持 Ctrl+V 粘贴截图 / 拖拽图片（PNG、JPG、WebP、GIF）
              </span>
            </div>
            {attachmentError && (
              <p className="px-1.5 text-[11px] text-rose-400">
                {attachmentError}
              </p>
            )}
          </div>

          {/* Properties Grid */}
          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-3">
            {workspaces.length > 0 && (
              <label className="space-y-1 sm:col-span-3">
                <span className="text-[11px] text-zinc-400">
                  所属项目 / 工作空间
                </span>
                <select
                  value={workspaceId}
                  onChange={(e) => setWorkspaceId(e.target.value)}
                  className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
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

            <label className="space-y-1">
              <span className="text-[11px] text-zinc-400">状态</span>
              <select
                value={status}
                onChange={(e) => setStatus(e.target.value as IssueStatus)}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
              >
                {BUILT_IN_STATUS_ORDER.map((s) => (
                  <option key={s} value={s}>
                    {STATUS_META[s].label} ({STATUS_META[s].zhLabel})
                  </option>
                ))}
              </select>
            </label>

            <label className="space-y-1">
              <span className="text-[11px] text-zinc-400">优先级</span>
              <select
                value={priority}
                onChange={(e) => setPriority(e.target.value as IssuePriority)}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
              >
                {PRIORITY_ORDER.map((p) => (
                  <option key={p} value={p}>
                    {PRIORITY_META[p].zhLabel} ({PRIORITY_META[p].label})
                  </option>
                ))}
              </select>
            </label>

            <label className="space-y-1">
              <span className="text-[11px] text-zinc-400">负责人 / Agent</span>
              <select
                value={assigneeValue}
                onChange={(e) => setAssigneeValue(e.target.value)}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
              >
                <option value="">未指派</option>
                <option value="human:developer">Developer (我)</option>
                {compatibleAgents.map((a) => {
                  const online =
                    selectedWorkspace?.target.kind !== "local" ||
                    isRuntimeAvailable(a.provider);
                  return (
                    <option key={a.id} value={`agent:${a.id}`}>
                      🤖 {a.name} {online ? "" : "(离线)"}
                    </option>
                  );
                })}
              </select>
            </label>

            <label className="space-y-1 sm:col-span-3">
              <span className="text-[11px] text-zinc-400">
                监控者（可选：默认人工手动；选 Agent 将自动只读审查并验收闭环）
              </span>
              <select
                value={supervisorAgentId}
                onChange={(e) => setSupervisorAgentId(e.target.value)}
                className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-200 outline-none focus:border-violet-500"
              >
                <option value="">👤 人工（手动监控，兼容原工作流）</option>
                {compatibleAgents.map((a) => {
                  const online =
                    selectedWorkspace?.target.kind !== "local" ||
                    isRuntimeAvailable(a.provider);
                  return (
                    <option key={a.id} value={a.id}>
                      🤖 {a.name}
                      {online ? "" : " (离线)"}
                    </option>
                  );
                })}
              </select>
            </label>
          </div>

          {/* Labels */}
          <div className="space-y-1.5">
            <span className="text-[11px] text-zinc-400">标签</span>
            <div className="flex flex-wrap items-center gap-1.5">
              {effectiveLabels.map((label) => {
                const active = selectedLabels.includes(label);
                return (
                  <button
                    key={label}
                    type="button"
                    onClick={() => toggleLabel(label)}
                    className={`rounded-md px-2 py-0.5 text-[11px] font-medium transition ${
                      active
                        ? `${labelChipStyle(label)} ring-2 ring-sky-400/60`
                        : "bg-zinc-900 text-zinc-500 ring-1 ring-zinc-800 hover:text-zinc-200"
                    }`}
                  >
                    {label}
                  </button>
                );
              })}
              <div className="flex items-center gap-1">
                <input
                  type="text"
                  value={customLabel}
                  onChange={(e) => setCustomLabel(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") {
                      e.preventDefault();
                      addCustomLabel();
                    }
                  }}
                  placeholder="+ 自定义标签"
                  className="w-24 rounded-md border border-zinc-800 bg-zinc-900 px-2 py-0.5 text-[11px] text-zinc-200 placeholder-zinc-600 outline-none focus:border-sky-500"
                />
                {customLabel.trim() && (
                  <button
                    type="button"
                    onClick={addCustomLabel}
                    className="rounded-md bg-zinc-800 p-1 text-zinc-300 hover:bg-zinc-700"
                  >
                    <Plus className="h-3 w-3" />
                  </button>
                )}
              </div>
            </div>
          </div>

          {/* Auto-dispatch switch */}
          <label
            className={`flex items-center justify-between rounded-xl border px-3 py-2.5 text-xs ${
              canAutoDispatch
                ? "cursor-pointer border-sky-500/30 bg-sky-500/8 text-sky-200"
                : "border-zinc-800/80 bg-zinc-900/40 text-zinc-500"
            }`}
          >
            <div className="flex items-center gap-2">
              {isAgentSelected ? (
                <Bot className="h-4 w-4 text-sky-400" />
              ) : (
                <User className="h-4 w-4 text-zinc-500" />
              )}
              <div>
                <div className="font-medium">创建后立即派发 Agent 执行</div>
                <div className="text-[11px] opacity-75">
                  {status === "backlog"
                    ? "Backlog 停泊区默认不自动触发（移出后再执行）"
                    : isAgentSelected
                      ? "将自动进入 In Progress 并在当前工作区运行该 Agent"
                      : "请先选择一位 Agent 作为负责人"}
                </div>
              </div>
            </div>
            <input
              type="checkbox"
              disabled={!canAutoDispatch}
              checked={autoDispatch && canAutoDispatch}
              onChange={(e) => setAutoDispatch(e.target.checked)}
              className="h-4 w-4 accent-sky-500"
            />
          </label>
        </div>

        <div className="mt-5 flex items-center justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={submitting || !title.trim()}
            className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400 disabled:opacity-50"
          >
            {autoDispatch && canAutoDispatch ? (
              <>
                <Play className="h-3.5 w-3.5 fill-current" />
                创建并启动 Agent
              </>
            ) : (
              <>
                <Plus className="h-3.5 w-3.5" />
                创建 Issue
              </>
            )}
          </button>
        </div>
      </form>
    </div>
  );
}
