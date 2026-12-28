import { useEffect, useMemo, useState } from "react";
import {
  Check,
  ChevronDown,
  ChevronRight,
  Copy,
  ExternalLink,
  FileCode2,
  GitBranch,
  Loader2,
  RefreshCw,
  Search,
} from "lucide-react";
import { adeApi } from "../../api/ade";
import { workbenchApi } from "../../api/tauri";
import type { WorkspaceDiffInfo, WorkspaceFileDiff } from "../../types";

interface IssueDiffViewProps {
  workspaceId?: string | null;
  diffInfo: WorkspaceDiffInfo | null;
  loading: boolean;
  issueChangedFiles: string[];
  selectedFile: string | null;
  onSelectFile: (path: string | null) => void;
  onRefresh: () => Promise<void>;
}

interface ParsedDiffLine {
  kind: "meta" | "hunk" | "add" | "del" | "ctx";
  oldLine: number | null;
  newLine: number | null;
  text: string;
}

function parseUnifiedDiff(raw: string): ParsedDiffLine[] {
  const lines = raw.split("\n");
  const parsed: ParsedDiffLine[] = [];
  let oldLn = 0;
  let newLn = 0;
  let inHunk = false;

  for (const line of lines) {
    if (line.startsWith("@@ ")) {
      const m = /^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@/.exec(line);
      if (m) {
        oldLn = Number(m[1]);
        newLn = Number(m[2]);
      }
      inHunk = true;
      parsed.push({ kind: "hunk", oldLine: null, newLine: null, text: line });
    } else if (
      !inHunk &&
      (line.startsWith("diff --git ") ||
        line.startsWith("index ") ||
        line.startsWith("--- ") ||
        line.startsWith("+++ ") ||
        line.startsWith("new file mode") ||
        line.startsWith("deleted file mode") ||
        line.startsWith("rename "))
    ) {
      parsed.push({ kind: "meta", oldLine: null, newLine: null, text: line });
    } else if (inHunk && line.startsWith("+")) {
      parsed.push({
        kind: "add",
        oldLine: null,
        newLine: newLn++,
        text: line.slice(1),
      });
    } else if (inHunk && line.startsWith("-")) {
      parsed.push({
        kind: "del",
        oldLine: oldLn++,
        newLine: null,
        text: line.slice(1),
      });
    } else if (inHunk && line.startsWith("\\")) {
      parsed.push({ kind: "meta", oldLine: null, newLine: null, text: line });
    } else if (inHunk) {
      parsed.push({
        kind: "ctx",
        oldLine: oldLn++,
        newLine: newLn++,
        text: line.startsWith(" ") ? line.slice(1) : line,
      });
    } else {
      parsed.push({ kind: "meta", oldLine: null, newLine: null, text: line });
    }
  }
  return parsed;
}

export function IssueDiffView({
  workspaceId,
  diffInfo,
  loading,
  issueChangedFiles,
  selectedFile,
  onSelectFile,
  onRefresh,
}: IssueDiffViewProps) {
  const [scope, setScope] = useState<"issue" | "workspace">(
    issueChangedFiles.length > 0 ? "issue" : "workspace",
  );
  const [fileQuery, setFileQuery] = useState("");
  const [showStat, setShowStat] = useState(false);
  const [fileDiffCache, setFileDiffCache] = useState<
    Record<string, WorkspaceFileDiff>
  >({});
  const [loadingFile, setLoadingFile] = useState<string | null>(null);
  const [copiedPath, setCopiedPath] = useState<string | null>(null);

  const effectiveScope =
    scope === "issue" && issueChangedFiles.length === 0 ? "workspace" : scope;

  const allFiles = useMemo(() => {
    if (effectiveScope === "issue") {
      return issueChangedFiles;
    }
    return diffInfo?.changedFiles ?? [];
  }, [effectiveScope, issueChangedFiles, diffInfo?.changedFiles]);

  const filteredFiles = useMemo(() => {
    const q = fileQuery.trim().toLowerCase();
    if (!q) return allFiles;
    return allFiles.filter((f) => f.toLowerCase().includes(q));
  }, [allFiles, fileQuery]);

  // If external caller jumped to a file outside the issue filter, switch to workspace scope
  useEffect(() => {
    if (
      selectedFile &&
      effectiveScope === "issue" &&
      !issueChangedFiles.includes(selectedFile)
    ) {
      setScope("workspace");
    }
  }, [selectedFile, effectiveScope, issueChangedFiles]);

  // Auto-select first file when none selected
  useEffect(() => {
    if (!selectedFile && filteredFiles.length > 0) {
      onSelectFile(filteredFiles[0]);
    }
  }, [selectedFile, filteredFiles, onSelectFile]);

  // Load real single-file git diff on demand
  useEffect(() => {
    if (!selectedFile) return;
    const cacheKey = `${workspaceId ?? ""}::${selectedFile}`;
    if (fileDiffCache[cacheKey]) return;
    let cancelled = false;
    setLoadingFile(selectedFile);
    void adeApi
      .getFileDiff(selectedFile, workspaceId)
      .then((res) => {
        if (!cancelled) {
          setFileDiffCache((prev) => ({ ...prev, [cacheKey]: res }));
        }
      })
      .finally(() => {
        if (!cancelled) {
          setLoadingFile((cur) => (cur === selectedFile ? null : cur));
        }
      });
    return () => {
      cancelled = true;
    };
  }, [selectedFile, workspaceId, fileDiffCache]);

  const handleFullRefresh = async () => {
    setFileDiffCache({});
    await onRefresh();
  };

  const activeFileDiff = selectedFile
    ? fileDiffCache[`${workspaceId ?? ""}::${selectedFile}`] ?? null
    : null;
  const parsedLines = useMemo(
    () => (activeFileDiff?.diff ? parseUnifiedDiff(activeFileDiff.diff) : []),
    [activeFileDiff?.diff],
  );

  const handleCopyDiff = () => {
    if (!activeFileDiff?.diff || !selectedFile) return;
    void navigator.clipboard.writeText(activeFileDiff.diff).then(() => {
      setCopiedPath(selectedFile);
      window.setTimeout(() => {
        setCopiedPath((cur) => (cur === selectedFile ? null : cur));
      }, 1500);
    });
  };

  return (
    <div className="flex min-h-0 flex-1 flex-col overflow-hidden">
      {/* Top Diff Toolbar */}
      <div className="flex flex-wrap items-center justify-between gap-2 border-b border-zinc-800/80 bg-zinc-950/90 px-4 py-2">
        <div className="flex flex-wrap items-center gap-2">
          <div className="flex items-center gap-1.5 text-xs font-semibold text-zinc-200">
            <GitBranch className="h-3.5 w-3.5 text-emerald-400" />
            <span>代码变更</span>
            {diffInfo?.branch && (
              <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400 ring-1 ring-zinc-800">
                {diffInfo.branch}
              </span>
            )}
          </div>

          {issueChangedFiles.length > 0 && (
            <div className="inline-flex rounded-md border border-zinc-800 bg-zinc-900 p-0.5 text-[10.5px]">
              <button
                type="button"
                onClick={() => setScope("issue")}
                className={`rounded px-2 py-0.5 font-medium transition ${
                  effectiveScope === "issue"
                    ? "bg-emerald-500/20 text-emerald-200"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                本 Issue ({issueChangedFiles.length})
              </button>
              <button
                type="button"
                onClick={() => setScope("workspace")}
                className={`rounded px-2 py-0.5 font-medium transition ${
                  effectiveScope === "workspace"
                    ? "bg-zinc-800 text-zinc-100"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                全部工作区 ({diffInfo?.changedFiles.length ?? 0})
              </button>
            </div>
          )}
        </div>

        <div className="flex items-center gap-1.5">
          {diffInfo?.diffStat && (
            <button
              type="button"
              onClick={() => setShowStat((v) => !v)}
              className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10.5px] text-zinc-400 ring-1 ring-zinc-800 transition hover:text-zinc-200"
            >
              {showStat ? (
                <ChevronDown className="h-3 w-3" />
              ) : (
                <ChevronRight className="h-3 w-3" />
              )}
              diff --stat
            </button>
          )}
          <button
            type="button"
            disabled={loading}
            onClick={() => void handleFullRefresh()}
            className="inline-flex items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10.5px] text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 disabled:opacity-50"
            title="刷新工作区变更与当前文件 Diff"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
            刷新
          </button>
        </div>
      </div>

      {showStat && diffInfo?.diffStat && (
        <div className="border-b border-zinc-800/80 bg-[#080a0f] px-4 py-2">
          <pre className="max-h-36 overflow-auto font-mono text-[10.5px] leading-4 text-zinc-300">
            {diffInfo.diffStat}
          </pre>
        </div>
      )}

      {/* Main Content */}
      {loading && !diffInfo ? (
        <div className="flex flex-1 items-center justify-center gap-2 text-xs text-zinc-500">
          <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
          正在读取 Git 工作区变更...
        </div>
      ) : diffInfo && !diffInfo.available ? (
        <div className="flex flex-1 items-center justify-center p-6 text-xs text-zinc-500">
          当前工作区未检测到 Git 仓库（若使用 Codex Cloud，改动保存在远端云容器内）。
        </div>
      ) : allFiles.length === 0 ? (
        <div className="flex flex-1 items-center justify-center p-6 text-xs text-zinc-500">
          工作区干净，暂无未提交改动。
        </div>
      ) : (
        <div className="flex min-h-0 flex-1 flex-col overflow-hidden md:flex-row">
          {/* File List Rail */}
          <div className="flex max-h-44 shrink-0 flex-col border-b border-zinc-800/80 bg-zinc-950/70 md:max-h-none md:w-64 md:border-r md:border-b-0">
            <div className="border-b border-zinc-800/70 p-2">
              <div className="relative">
                <Search className="pointer-events-none absolute top-1/2 left-2 h-3 w-3 -translate-y-1/2 text-zinc-500" />
                <input
                  type="text"
                  value={fileQuery}
                  onChange={(e) => setFileQuery(e.target.value)}
                  placeholder="过滤文件名..."
                  className="w-full rounded-md border border-zinc-800 bg-zinc-900 py-1 pr-2 pl-6.5 text-[11px] text-zinc-200 placeholder-zinc-500 outline-none focus:border-emerald-500/60"
                />
              </div>
            </div>
            <div className="min-h-0 flex-1 overflow-y-auto p-1.5 space-y-0.5">
              {filteredFiles.map((file) => {
                const active = selectedFile === file;
                const parts = file.split("/");
                const base = parts[parts.length - 1];
                const dir = parts.slice(0, -1).join("/");
                return (
                  <button
                    key={file}
                    type="button"
                    onClick={() => onSelectFile(file)}
                    title={file}
                    className={`flex w-full flex-col rounded-md px-2 py-1.5 text-left transition ${
                      active
                        ? "bg-emerald-500/15 text-emerald-200 ring-1 ring-emerald-500/35"
                        : "text-zinc-300 hover:bg-zinc-900"
                    }`}
                  >
                    <div className="flex items-center gap-1.5">
                      <FileCode2
                        className={`h-3 w-3 shrink-0 ${
                          active ? "text-emerald-400" : "text-zinc-500"
                        }`}
                      />
                      <span className="truncate font-mono text-[11px] font-medium">
                        {base}
                      </span>
                    </div>
                    {dir && (
                      <span className="mt-0.5 truncate pl-4.5 font-mono text-[9.5px] text-zinc-500">
                        {dir}
                      </span>
                    )}
                  </button>
                );
              })}
              {filteredFiles.length === 0 && (
                <div className="p-3 text-center text-[11px] text-zinc-500">
                  无匹配文件
                </div>
              )}
            </div>
          </div>

          {/* Real File Diff Pane */}
          <div className="flex min-h-0 min-w-0 flex-1 flex-col overflow-hidden bg-[#080a0f]">
            {selectedFile && (
              <div className="flex items-center justify-between gap-2 border-b border-zinc-800/80 bg-zinc-950/80 px-3 py-1.5">
                <div className="flex min-w-0 items-center gap-2">
                  <span
                    className="truncate font-mono text-[11px] font-medium text-zinc-200"
                    title={selectedFile}
                  >
                    {selectedFile}
                  </span>
                  {activeFileDiff?.isUntracked && (
                    <span className="shrink-0 rounded bg-emerald-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-emerald-300">
                      新增文件
                    </span>
                  )}
                  {activeFileDiff?.truncated && (
                    <span className="shrink-0 rounded bg-amber-500/15 px-1.5 py-0.5 text-[9.5px] font-medium text-amber-300">
                      已截断预览
                    </span>
                  )}
                </div>
                <button
                  type="button"
                  onClick={() =>
                    void workbenchApi.openWorkspaceFile(
                      { path: selectedFile },
                      undefined,
                      workspaceId,
                    )
                  }
                  title={selectedFile}
                  className="ml-auto inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-sky-400 transition hover:bg-zinc-800 hover:text-sky-300"
                >
                  <ExternalLink className="h-3 w-3" />
                  打开文件
                </button>
                {activeFileDiff?.diff && (
                  <button
                    type="button"
                    onClick={handleCopyDiff}
                    className="inline-flex shrink-0 items-center gap-1 rounded px-1.5 py-0.5 text-[10px] text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-200"
                  >
                    {copiedPath === selectedFile ? (
                      <>
                        <Check className="h-3 w-3 text-emerald-400" />
                        <span className="text-emerald-300">已复制</span>
                      </>
                    ) : (
                      <>
                        <Copy className="h-3 w-3" />
                        <span>复制补丁</span>
                      </>
                    )}
                  </button>
                )}
              </div>
            )}

            <div className="min-h-0 flex-1 overflow-auto">
              {!selectedFile ? (
                <div className="flex h-full items-center justify-center text-xs text-zinc-500">
                  在左侧选择一个文件查看真实代码 Diff
                </div>
              ) : loadingFile === selectedFile ? (
                <div className="flex h-full items-center justify-center gap-2 text-xs text-zinc-500">
                  <Loader2 className="h-4 w-4 animate-spin text-emerald-400" />
                  正在加载 {selectedFile} 的 Diff...
                </div>
              ) : activeFileDiff?.isBinary ? (
                <div className="p-6 text-xs text-zinc-400">
                  该文件为二进制文件（如图片、uasset 或编译产物），暂不展示文本 Diff。
                </div>
              ) : parsedLines.length === 0 ? (
                <div className="p-6 text-xs text-zinc-500">
                  当前文件相对 HEAD 无文本差异（可能已提交、已还原，或仅在远端/云端修改）。
                </div>
              ) : (
                <div className="mc-code-surface min-w-max py-2 font-mono">
                  {parsedLines.map((line, i) => {
                    const rowClass =
                      line.kind === "add"
                        ? "bg-emerald-500/[0.11] text-emerald-200"
                        : line.kind === "del"
                          ? "bg-rose-500/[0.11] text-rose-200"
                          : line.kind === "hunk"
                            ? "bg-sky-500/[0.09] text-sky-300"
                            : line.kind === "meta"
                              ? "text-zinc-500"
                              : "text-zinc-300";
                    const prefix =
                      line.kind === "add"
                        ? "+"
                        : line.kind === "del"
                          ? "-"
                          : line.kind === "ctx"
                            ? " "
                            : "";
                    return (
                      <div key={i} className={`flex px-2 ${rowClass}`}>
                        <span className="w-10 shrink-0 select-none pr-2 text-right text-[10px] text-zinc-600">
                          {line.oldLine ?? ""}
                        </span>
                        <span className="w-10 shrink-0 select-none pr-2 text-right text-[10px] text-zinc-600">
                          {line.newLine ?? ""}
                        </span>
                        <span className="w-4 shrink-0 select-none text-center opacity-80">
                          {prefix}
                        </span>
                        <span className="whitespace-pre pr-4">
                          {line.text || "\u00A0"}
                        </span>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>
        </div>
      )}
    </div>
  );
}
