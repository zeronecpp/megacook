import { useMemo, useState } from "react";
import {
  FileCode2,
  Hammer,
  Loader2,
  Play,
  Rocket,
  Search,
  SlidersHorizontal,
  Square,
  Terminal,
  Wrench,
  X,
} from "lucide-react";
import type { TaskCategory, TaskDefinition, TaskRunSummary } from "../types";

interface TaskCatalogProps {
  tasks: TaskDefinition[];
  discoveredBats: TaskDefinition[];
  activeRuns: TaskRunSummary[];
  onRunTask: (taskId: string, params?: Record<string, string>) => void;
  onCancelRun: (runId: string) => void;
}

type TabKey = "launch" | "script" | "build" | "maintenance" | "bat_script";

const TABS: Array<{ key: TabKey; label: string; icon: typeof Rocket }> = [
  { key: "launch", label: "启动与联机", icon: Rocket },
  { key: "script", label: "脚本与协议", icon: FileCode2 },
  { key: "build", label: "构建与烘焙", icon: Hammer },
  { key: "maintenance", label: "检查与维护", icon: Wrench },
  { key: "bat_script", label: "全部 .bat", icon: Terminal },
];

export function TaskCatalog({
  tasks,
  discoveredBats,
  activeRuns,
  onRunTask,
  onCancelRun,
}: TaskCatalogProps) {
  const [activeTab, setActiveTab] = useState<TabKey>("launch");
  const [search, setSearch] = useState("");
  const [paramTask, setParamTask] = useState<TaskDefinition | null>(null);
  const [paramValues, setParamValues] = useState<Record<string, string>>({});

  const items = useMemo(() => {
    const source: TaskDefinition[] =
      activeTab === "bat_script"
        ? discoveredBats
        : tasks.filter((t) => t.category === (activeTab as TaskCategory));

    const q = search.trim().toLowerCase();
    if (!q) return source;
    return source.filter(
      (t) =>
        t.name.toLowerCase().includes(q) ||
        t.description.toLowerCase().includes(q) ||
        t.commandPreview.toLowerCase().includes(q) ||
        (t.sourceBat?.toLowerCase().includes(q) ?? false),
    );
  }, [activeTab, tasks, discoveredBats, search]);

  const openParamDialog = (task: TaskDefinition) => {
    const defaults: Record<string, string> = {};
    for (const p of task.params) {
      defaults[p.key] = p.defaultValue;
    }
    setParamValues(defaults);
    setParamTask(task);
  };

  const handlePrimaryClick = (task: TaskDefinition) => {
    const running = activeRuns.find(
      (r) => r.status === "running" && r.taskId === task.id,
    );
    if (running) {
      onCancelRun(running.runId);
      return;
    }
    if (task.params.length > 0 && task.id === "build-cook-client") {
      openParamDialog(task);
      return;
    }
    onRunTask(task.id);
  };

  const handleSubmitParams = (e: React.FormEvent) => {
    e.preventDefault();
    if (!paramTask) return;
    onRunTask(paramTask.id, paramValues);
    setParamTask(null);
  };

  return (
    <section className="flex min-h-0 flex-1 flex-col space-y-3">
      {/* Tabs + Search */}
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="flex flex-wrap items-center gap-1 rounded-lg bg-zinc-900/90 p-1 ring-1 ring-zinc-800">
          {TABS.map(({ key, label, icon: Icon }) => {
            const selected = activeTab === key;
            const count =
              key === "bat_script"
                ? discoveredBats.length
                : tasks.filter((t) => t.category === key).length;
            return (
              <button
                key={key}
                onClick={() => setActiveTab(key)}
                className={`flex items-center gap-1.5 rounded-md px-2.5 py-1.5 text-xs font-medium transition ${
                  selected
                    ? "bg-zinc-800 text-zinc-100 shadow-sm"
                    : "text-zinc-400 hover:text-zinc-200"
                }`}
              >
                <Icon className="h-3.5 w-3.5" />
                <span>{label}</span>
                <span
                  className={`rounded px-1 text-[10px] ${
                    selected
                      ? "bg-zinc-700 text-zinc-200"
                      : "bg-zinc-800/70 text-zinc-500"
                  }`}
                >
                  {count}
                </span>
              </button>
            );
          })}
        </div>

        <div className="relative min-w-[180px] flex-1 sm:max-w-[220px]">
          <Search className="pointer-events-none absolute top-1/2 left-2.5 h-3.5 w-3.5 -translate-y-1/2 text-zinc-500" />
          <input
            type="text"
            value={search}
            onChange={(e) => setSearch(e.target.value)}
            placeholder="过滤任务或脚本..."
            className="w-full rounded-lg border border-zinc-800 bg-zinc-900/80 py-1.5 pr-7 pl-8 text-xs text-zinc-200 placeholder-zinc-500 outline-none transition focus:border-sky-500/60"
          />
          {search && (
            <button
              onClick={() => setSearch("")}
              className="absolute top-1/2 right-2 -translate-y-1/2 text-zinc-500 hover:text-zinc-300"
            >
              <X className="h-3.5 w-3.5" />
            </button>
          )}
        </div>
      </div>

      {/* Task List */}
      <div className="min-h-0 flex-1 space-y-2 overflow-y-auto pr-1">
        {items.length === 0 ? (
          <div className="flex h-32 items-center justify-center rounded-xl border border-dashed border-zinc-800 text-xs text-zinc-500">
            没有匹配的任务或脚本
          </div>
        ) : (
          items.map((task) => {
            const running = activeRuns.find(
              (r) => r.status === "running" && r.taskId === task.id,
            );
            return (
              <div
                key={task.id}
                className="group flex items-center justify-between gap-3 rounded-xl border border-zinc-800/80 bg-zinc-900/50 px-3.5 py-2.5 transition hover:border-zinc-700 hover:bg-zinc-900/90"
              >
                <div className="min-w-0 flex-1">
                  <div className="flex flex-wrap items-center gap-2">
                    <span className="text-xs font-semibold text-zinc-100">
                      {task.name}
                    </span>
                    {task.sourceBat && activeTab !== "bat_script" && (
                      <span className="rounded bg-zinc-800/90 px-1.5 py-0.5 font-mono text-[10px] text-zinc-400">
                        {task.sourceBat}
                      </span>
                    )}
                    {task.mode === "detached" && (
                      <span className="rounded bg-violet-500/15 px-1.5 py-0.5 text-[10px] text-violet-300">
                        独立窗口
                      </span>
                    )}
                  </div>
                  <p className="mt-0.5 truncate text-[11px] text-zinc-400">
                    {task.description}
                  </p>
                  <p
                    className="mt-1 truncate font-mono text-[10px] text-zinc-500"
                    title={task.commandPreview}
                  >
                    $ {task.commandPreview}
                  </p>
                </div>

                <div className="flex shrink-0 items-center gap-1.5">
                  {task.params.length > 0 && !running && (
                    <button
                      onClick={() => openParamDialog(task)}
                      title="配置参数后运行"
                      className="flex h-8 w-8 items-center justify-center rounded-lg bg-zinc-800/80 text-zinc-400 transition hover:bg-zinc-700 hover:text-zinc-100"
                    >
                      <SlidersHorizontal className="h-3.5 w-3.5" />
                    </button>
                  )}

                  <button
                    onClick={() => handlePrimaryClick(task)}
                    className={`flex h-8 items-center gap-1.5 rounded-lg px-3 text-xs font-medium transition ${
                      running
                        ? "bg-rose-500/20 text-rose-300 ring-1 ring-rose-500/40 hover:bg-rose-500/30"
                        : task.mode === "detached"
                          ? "bg-violet-500/15 text-violet-200 ring-1 ring-violet-500/30 hover:bg-violet-500/25"
                          : "bg-zinc-800 text-zinc-200 ring-1 ring-zinc-700 hover:bg-sky-500/20 hover:text-sky-200 hover:ring-sky-500/40"
                    }`}
                  >
                    {running ? (
                      <>
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        <span>停止</span>
                        <Square className="hidden h-3 w-3" />
                      </>
                    ) : task.mode === "detached" ? (
                      <>
                        <Rocket className="h-3.5 w-3.5" />
                        <span>启动</span>
                      </>
                    ) : (
                      <>
                        <Play className="h-3.5 w-3.5 fill-current" />
                        <span>运行</span>
                      </>
                    )}
                  </button>
                </div>
              </div>
            );
          })
        )}
      </div>

      {/* Parameter Dialog */}
      {paramTask && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/65 p-4 backdrop-blur-xs">
          <form
            onSubmit={handleSubmitParams}
            className="w-full max-w-md rounded-2xl border border-zinc-800 bg-zinc-950 p-5 shadow-2xl"
          >
            <div className="flex items-start justify-between gap-3">
              <div>
                <h3 className="text-sm font-semibold text-zinc-100">
                  运行参数 · {paramTask.name}
                </h3>
                <p className="mt-0.5 text-xs text-zinc-400">
                  {paramTask.description}
                </p>
              </div>
              <button
                type="button"
                onClick={() => setParamTask(null)}
                className="rounded-md p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="mt-4 space-y-3">
              {paramTask.params.map((p) => (
                <div key={p.key}>
                  {p.kind === "boolean" ? (
                    <label className="flex cursor-pointer items-center justify-between rounded-lg border border-zinc-800 bg-zinc-900/70 px-3 py-2 text-xs text-zinc-200">
                      <span>{p.label}</span>
                      <input
                        type="checkbox"
                        checked={paramValues[p.key] === "true"}
                        onChange={(e) =>
                          setParamValues((prev) => ({
                            ...prev,
                            [p.key]: String(e.target.checked),
                          }))
                        }
                        className="h-4 w-4 accent-sky-500"
                      />
                    </label>
                  ) : (
                    <label className="block space-y-1.5">
                      <span className="text-xs font-medium text-zinc-300">
                        {p.label}
                      </span>
                      <input
                        type="text"
                        value={paramValues[p.key] ?? ""}
                        placeholder={p.placeholder}
                        onChange={(e) =>
                          setParamValues((prev) => ({
                            ...prev,
                            [p.key]: e.target.value,
                          }))
                        }
                        className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-500"
                      />
                    </label>
                  )}
                </div>
              ))}
            </div>

            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setParamTask(null)}
                className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
              >
                取消
              </button>
              <button
                type="submit"
                className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
              >
                <Play className="h-3.5 w-3.5 fill-current" />
                立即运行
              </button>
            </div>
          </form>
        </div>
      )}
    </section>
  );
}
