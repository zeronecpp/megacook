import {
  AlertTriangle,
  ArrowRight,
  Code2,
  Cpu,
  DownloadCloud,
  Loader2,
  Play,
  Rocket,
  Square,
  Zap,
} from "lucide-react";
import type { TaskRunSummary, WorkspaceSnapshot } from "../types";

interface QuickActionsProps {
  snapshot: WorkspaceSnapshot | null;
  activeRuns: TaskRunSummary[];
  compileBeforeLaunch: boolean;
  onToggleCompileBeforeLaunch: () => void;
  onRunTask: (taskId: string, params?: Record<string, string>) => void;
  onCancelRun: (runId: string) => void;
  onShowSvnConflicts?: () => void;
}

export function QuickActions({
  snapshot,
  activeRuns,
  compileBeforeLaunch,
  onToggleCompileBeforeLaunch,
  onRunTask,
  onCancelRun,
  onShowSvnConflicts,
}: QuickActionsProps) {
  const findActive = (ids: string[]) =>
    activeRuns.find((r) => r.status === "running" && ids.includes(r.taskId));

  const vcsRun = findActive(["sync-all", "git-pull", "svn-update"]);
  const editorBuildRun = findActive(["build-editor"]);
  const tsRun = findActive(["build-ts", "ts-watch", "ts-clean-build", "compile-script"]);
  const launchRun = findActive(["launch-editor"]);
  const fullPipeRun = findActive(["pipeline-full"]);
  const svnConflictCount = snapshot?.svn.conflicts?.length ?? 0;

  const hasGit = Boolean(snapshot?.health.hasGit);
  const hasSvn = Boolean(snapshot?.health.hasSvn);
  const hasUproject = Boolean(snapshot?.health.hasUproject);
  const hasTsPackage = Boolean(snapshot?.health.hasTsPackage);

  const uprojectLabel = snapshot?.uprojectName || "项目工程";
  const editorTargetLabel =
    snapshot?.projectConfig?.engine?.editorTarget ||
    (snapshot?.uprojectName
      ? `${snapshot.uprojectName.replace(/\.uproject$/i, "")}Editor`
      : "Editor");
  const tsDir = snapshot?.projectConfig?.engine?.typescriptDir || "TypeScript";

  return (
    <section className="space-y-3">
      <div className="flex items-center justify-between">
        <h2 className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
          高频核心操作
        </h2>
        <span className="text-[11px] text-zinc-500">
          基于当前工作区与项目配置自动适配
        </span>
      </div>

      {/* Core Cards */}
      <div className="grid grid-cols-1 gap-3 sm:grid-cols-2">
        {/* Card 1: Git / SVN Sync */}
        {(hasGit || hasSvn) && (
          <div
            className={`group flex flex-col justify-between rounded-xl border bg-zinc-900/70 p-3.5 transition hover:bg-zinc-900 ${
              svnConflictCount > 0
                ? "border-rose-500/45 hover:border-rose-400/70"
                : "border-zinc-800/90 hover:border-emerald-500/40"
            }`}
          >
            <div className="flex items-start justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-emerald-500/15 text-emerald-400 ring-1 ring-emerald-500/25">
                  <DownloadCloud className="h-4.5 w-4.5" />
                </div>
                <div>
                  <h3 className="text-sm font-semibold text-zinc-100">
                    {hasGit && hasSvn
                      ? "拉取 Git + SVN"
                      : hasSvn
                        ? "拉取 SVN"
                        : "拉取 Git"}
                  </h3>
                  <p className="text-xs text-zinc-400">
                    {hasGit && hasSvn
                      ? "同步代码仓库与资源工作副本"
                      : hasSvn
                        ? "同步 SVN 资源与配置"
                        : "执行 git pull --autostash 同步代码"}
                  </p>
                </div>
              </div>
              {svnConflictCount > 0 && (
                <button
                  onClick={onShowSvnConflicts}
                  className="flex shrink-0 items-center gap-1 rounded-md bg-rose-500/20 px-2 py-0.5 text-[11px] font-medium text-rose-200 ring-1 ring-rose-500/40 transition hover:bg-rose-500/30"
                  title={snapshot?.svn.conflicts.map((c) => c.path).join("\n")}
                >
                  <AlertTriangle className="h-3 w-3 text-rose-400" />
                  {svnConflictCount} 冲突
                </button>
              )}
            </div>

            <div className="mt-3.5 flex items-center gap-2">
              {vcsRun ? (
                <button
                  onClick={() => onCancelRun(vcsRun.runId)}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-rose-500/20 px-3 py-1.5 text-xs font-medium text-rose-300 ring-1 ring-rose-500/35 transition hover:bg-rose-500/30"
                >
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  停止 ({vcsRun.taskName})
                </button>
              ) : (
                <button
                  onClick={() => onRunTask("sync-all")}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-emerald-500/20 px-3 py-1.5 text-xs font-semibold text-emerald-200 ring-1 ring-emerald-500/35 transition hover:bg-emerald-500/30"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  {hasGit && hasSvn ? "一键全拉" : "拉取更新"}
                </button>
              )}
              {hasGit && hasSvn && (
                <>
                  <button
                    disabled={Boolean(vcsRun)}
                    onClick={() => onRunTask("git-pull")}
                    className="rounded-lg bg-zinc-800/90 px-2.5 py-1.5 text-xs font-medium text-zinc-300 transition hover:bg-zinc-700 hover:text-white disabled:opacity-40"
                    title="仅执行 git pull --autostash（自动暂存并恢复本地改动）"
                  >
                    Git
                  </button>
                  <button
                    disabled={Boolean(vcsRun)}
                    onClick={() => onRunTask("svn-update")}
                    className="rounded-lg bg-zinc-800/90 px-2.5 py-1.5 text-xs font-medium text-zinc-300 transition hover:bg-zinc-700 hover:text-white disabled:opacity-40"
                    title="仅执行 svn update"
                  >
                    SVN
                  </button>
                </>
              )}
            </div>
          </div>
        )}

        {/* Card 2: Build Editor */}
        {hasUproject && (
          <div className="group flex flex-col justify-between rounded-xl border border-zinc-800/90 bg-zinc-900/70 p-3.5 transition hover:border-amber-500/40 hover:bg-zinc-900">
            <div className="flex items-start justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-amber-500/15 text-amber-400 ring-1 ring-amber-500/25">
                  <Cpu className="h-4.5 w-4.5" />
                </div>
                <div>
                  <div className="flex items-center gap-1.5">
                    <h3 className="text-sm font-semibold text-zinc-100">
                      编译 Editor
                    </h3>
                  </div>
                  <p className="text-xs text-zinc-400">
                    {editorTargetLabel} Win64 Development + SCW
                  </p>
                </div>
              </div>
            </div>

            <div className="mt-3.5 flex items-center gap-2">
              {editorBuildRun ? (
                <button
                  onClick={() => onCancelRun(editorBuildRun.runId)}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-rose-500/20 px-3 py-1.5 text-xs font-medium text-rose-300 ring-1 ring-rose-500/35 transition hover:bg-rose-500/30"
                >
                  <Square className="h-3 w-3 fill-current" />
                  停止编译
                </button>
              ) : (
                <button
                  onClick={() => onRunTask("build-editor")}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-amber-500/20 px-3 py-1.5 text-xs font-semibold text-amber-200 ring-1 ring-amber-500/35 transition hover:bg-amber-500/30"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  编译 Editor
                </button>
              )}
              {snapshot?.health.editorRunning && (
                <span
                  className="rounded-md bg-amber-500/10 px-2 py-1 text-[11px] text-amber-300"
                  title="UnrealEditor 正在运行，可能导致 DLL 占用"
                >
                  编辑器已开
                </span>
              )}
            </div>
          </div>
        )}

        {/* Card 3: Build TypeScript */}
        {hasTsPackage && (
          <div className="group flex flex-col justify-between rounded-xl border border-zinc-800/90 bg-zinc-900/70 p-3.5 transition hover:border-sky-500/40 hover:bg-zinc-900">
            <div className="flex items-start justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-sky-500/15 text-sky-400 ring-1 ring-sky-500/25">
                  <Code2 className="h-4.5 w-4.5" />
                </div>
                <div>
                  <div className="flex items-center gap-1.5">
                    <h3 className="text-sm font-semibold text-zinc-100">
                      编译 TypeScript
                    </h3>
                    <span className="rounded bg-zinc-800 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                      {tsDir}/package.json
                    </span>
                  </div>
                  <p className="text-xs text-zinc-400">
                    {hasUproject
                      ? "TS 有更新按需生成类型 + npm run build"
                      : "执行 npm run build 构建脚本"}
                  </p>
                </div>
              </div>
            </div>

            <div className="mt-3.5 flex items-center gap-2">
              {tsRun ? (
                <button
                  onClick={() => onCancelRun(tsRun.runId)}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-rose-500/20 px-3 py-1.5 text-xs font-medium text-rose-300 ring-1 ring-rose-500/35 transition hover:bg-rose-500/30"
                >
                  <Loader2 className="h-3.5 w-3.5 animate-spin" />
                  停止 ({tsRun.taskName})
                </button>
              ) : (
                <button
                  onClick={() => onRunTask("build-ts")}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-sky-500/20 px-3 py-1.5 text-xs font-semibold text-sky-200 ring-1 ring-sky-500/35 transition hover:bg-sky-500/30"
                >
                  <Play className="h-3.5 w-3.5 fill-current" />
                  编译 TS
                </button>
              )}
              <button
                disabled={Boolean(tsRun)}
                onClick={() => onRunTask("ts-watch")}
                className="rounded-lg bg-zinc-800/90 px-2.5 py-1.5 text-xs font-medium text-zinc-300 transition hover:bg-zinc-700 hover:text-white disabled:opacity-40"
                title="启动 tsc --watch 增量监听"
              >
                Watch
              </button>
            </div>
          </div>
        )}

        {/* Card 4: Launch Editor */}
        {hasUproject && (
          <div className="group flex flex-col justify-between rounded-xl border border-zinc-800/90 bg-zinc-900/70 p-3.5 transition hover:border-violet-500/40 hover:bg-zinc-900">
            <div className="flex items-start justify-between gap-2">
              <div className="flex items-center gap-2.5">
                <div className="flex h-9 w-9 shrink-0 items-center justify-center rounded-lg bg-violet-500/15 text-violet-400 ring-1 ring-violet-500/25">
                  <Rocket className="h-4.5 w-4.5" />
                </div>
                <div>
                  <h3 className="text-sm font-semibold text-zinc-100">
                    启动 Editor
                  </h3>
                  <p className="text-xs text-zinc-400">
                    {compileBeforeLaunch
                      ? `先编译 ${editorTargetLabel} (UBT)，成功后启动`
                      : `UnrealEditor.exe 打开 ${uprojectLabel}`}
                  </p>
                </div>
              </div>
            </div>

            <div className="mt-3.5 flex items-center gap-2">
              {launchRun ? (
                <button
                  onClick={() => onCancelRun(launchRun.runId)}
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-rose-500/20 px-3 py-1.5 text-xs font-medium text-rose-300 ring-1 ring-rose-500/35 transition hover:bg-rose-500/30"
                >
                  <Square className="h-3 w-3 fill-current" />
                  停止 ({launchRun.taskName})
                </button>
              ) : (
                <button
                  onClick={() =>
                    onRunTask("launch-editor", {
                      compile: String(compileBeforeLaunch),
                    })
                  }
                  className="flex flex-1 items-center justify-center gap-1.5 rounded-lg bg-violet-500/20 px-3 py-1.5 text-xs font-semibold text-violet-200 ring-1 ring-violet-500/35 transition hover:bg-violet-500/30"
                >
                  <Rocket className="h-3.5 w-3.5" />
                  {compileBeforeLaunch ? "编译并启动" : "启动 Editor"}
                </button>
              )}
              <button
                type="button"
                role="switch"
                aria-checked={compileBeforeLaunch}
                disabled={Boolean(launchRun)}
                onClick={onToggleCompileBeforeLaunch}
                className={`flex items-center gap-1.5 rounded-lg px-2.5 py-1.5 text-xs font-medium transition disabled:opacity-40 ${
                  compileBeforeLaunch
                    ? "bg-amber-500/20 text-amber-200 ring-1 ring-amber-500/40"
                    : "bg-zinc-800/80 text-zinc-400 hover:text-zinc-200"
                }`}
                title={`开启后，启动前会先通过 UBT 编译 ${editorTargetLabel}`}
              >
                <span
                  className={`inline-flex h-3.5 w-6 items-center rounded-full p-0.5 transition-colors ${
                    compileBeforeLaunch ? "bg-amber-400" : "bg-zinc-600"
                  }`}
                >
                  <span
                    className={`h-2.5 w-2.5 rounded-full bg-zinc-950 transition-transform ${
                      compileBeforeLaunch ? "translate-x-2.5" : "translate-x-0"
                    }`}
                  />
                </span>
                <span>编译</span>
              </button>
            </div>
          </div>
        )}
      </div>

      {/* One-Click Pipeline Bar (UE Projects) */}
      {hasUproject && (
        <div>
          <button
            onClick={() =>
              fullPipeRun
                ? onCancelRun(fullPipeRun.runId)
                : onRunTask("pipeline-full")
            }
            className="flex w-full items-center justify-between gap-2 rounded-xl border border-zinc-800/80 bg-zinc-900/50 px-3.5 py-2.5 text-left transition hover:border-amber-500/40 hover:bg-zinc-900"
          >
            <div className="flex min-w-0 items-center gap-2.5">
              {fullPipeRun ? (
                <Loader2 className="h-4 w-4 shrink-0 animate-spin text-amber-400" />
              ) : (
                <Zap className="h-4 w-4 shrink-0 text-amber-400" />
              )}
              <div className="min-w-0">
                <div className="truncate text-xs font-semibold text-zinc-200">
                  {fullPipeRun ? "停止一键开工..." : "一键开工"}
                </div>
                <div className="flex flex-wrap items-center gap-1 text-[11px] text-zinc-500">
                  {(hasGit || hasSvn) && (
                    <>
                      <span>
                        {hasGit && hasSvn
                          ? "Git(autostash)+SVN"
                          : hasSvn
                            ? "SVN"
                            : "Git(autostash)"}
                      </span>
                      <ArrowRight className="h-2.5 w-2.5" />
                    </>
                  )}
                  <span>编译 Editor</span>
                  {hasTsPackage && (
                    <>
                      <ArrowRight className="h-2.5 w-2.5" />
                      <span>编译 TS</span>
                    </>
                  )}
                  <ArrowRight className="h-2.5 w-2.5" />
                  <span>启动 Editor</span>
                </div>
              </div>
            </div>
            <span className="shrink-0 rounded-md bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-zinc-200">
              {fullPipeRun ? "停止" : "运行"}
            </span>
          </button>
        </div>
      )}
    </section>
  );
}
