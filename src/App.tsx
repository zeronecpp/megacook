import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { AlertTriangle, X } from "lucide-react";
import { adeApi } from "./api/ade";
import { workbenchApi } from "./api/tauri";
import { AgentsView } from "./components/ade/AgentsView";
import { BoardView } from "./components/ade/BoardView";
import { ProjectsView } from "./components/ProjectsView";
import { QuickActions } from "./components/QuickActions";
import { SettingsModal } from "./components/SettingsModal";
import { SpaceRail } from "./components/SpaceRail";
import { SvnConflictBanner } from "./components/SvnConflictBanner";
import { TaskCatalog } from "./components/TaskCatalog";
import { TerminalPanel } from "./components/TerminalPanel";
import { TopBar } from "./components/TopBar";
import type {
  AddCommentRequest,
  AdeSnapshot,
  AdeStreamEvent,
  AppSpace,
  CreateIssueRequest,
  IssueStatus,
  LogLine,
  SaveAgentRequest,
  SaveWorkspaceRequest,
  TaskCatalogResponse,
  TaskRunSummary,
  TaskStreamEvent,
  UpdateIssueRequest,
  WorkspaceConfig,
  WorkspaceListResponse,
  WorkspaceSnapshot,
} from "./types";

const MAX_CLIENT_LOGS = 5000;

const EMPTY_ADE: AdeSnapshot = {
  issues: [],
  agents: [],
  runtimes: [],
  runs: [],
  handoffs: {},
  autoUpdateRuntimes: true,
  autoResumeOnQuota: true,
  runtimeUpdates: [],
  sessions: [],
};

export function App() {
  const [activeSpace, setActiveSpace] = useState<AppSpace>("board");
  const activeSpaceRef = useRef<AppSpace>(activeSpace);
  activeSpaceRef.current = activeSpace;
  const [workspaceList, setWorkspaceList] = useState<WorkspaceListResponse>({
    workspaces: [],
    activeWorkspaceId: "",
    snapshots: [],
  });
  const [snapshot, setSnapshot] = useState<WorkspaceSnapshot | null>(null);
  const [boardWorkspaceFilter, setBoardWorkspaceFilter] = useState<string>("all");
  const [pendingCreateWorkspaceId, setPendingCreateWorkspaceId] = useState<
    string | null
  >(null);
  const [catalog, setCatalog] = useState<TaskCatalogResponse>({
    tasks: [],
    discoveredBats: [],
  });
  const [runs, setRuns] = useState<TaskRunSummary[]>([]);
  const runsRef = useRef<TaskRunSummary[]>([]);
  runsRef.current = runs;
  const [selectedRunId, setSelectedRunId] = useState<string | null>(null);
  const [compileBeforeLaunch, setCompileBeforeLaunch] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem("megacook.compileBeforeLaunch") === "true";
    } catch {
      return false;
    }
  });

  const toggleCompileBeforeLaunch = useCallback(() => {
    setCompileBeforeLaunch((prev) => {
      const next = !prev;
      try {
        window.localStorage.setItem("megacook.compileBeforeLaunch", String(next));
      } catch {
        // ignore storage errors
      }
      return next;
    });
  }, []);

  const [ade, setAde] = useState<AdeSnapshot>(EMPTY_ADE);
  const [selectedIssueId, setSelectedIssueId] = useState<string | null>(null);

  const [refreshing, setRefreshing] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [errorBanner, setErrorBanner] = useState<string | null>(null);
  const [failedTaskNotice, setFailedTaskNotice] = useState<{
    runId: string;
    taskName: string;
  } | null>(null);
  const [svnBannerDismissed, setSvnBannerDismissed] = useState(false);
  const prevConflictKeyRef = useRef<string>("");
  const startupAutoUpdateTriggeredRef = useRef(false);

  const refreshWorkspace = useCallback(async () => {
    setRefreshing(true);
    try {
      const [wsList, cat, adeSnap] = await Promise.all([
        workbenchApi.listWorkspaces(),
        workbenchApi.listTasks(),
        adeApi.getSnapshot(),
      ]);
      setWorkspaceList(wsList);
      const activeSnap =
        wsList.snapshots.find((s) => s.workspaceId === wsList.activeWorkspaceId) ??
        wsList.snapshots.find((s) => s.workspaceTarget?.kind === "local") ??
        wsList.snapshots[0] ??
        (await workbenchApi.getWorkspaceSnapshot());
      setSnapshot(activeSnap);
      setCatalog(cat);
      setAde(adeSnap);
      return adeSnap;
    } catch (err) {
      setErrorBanner(String(err));
      return null;
    } finally {
      setRefreshing(false);
    }
  }, []);

  useEffect(() => {
    if (snapshot?.projectConfig?.appTitle) {
      document.title = `${snapshot.projectConfig.appTitle} · Agent Development Environment`;
    }
  }, [snapshot?.projectConfig?.appTitle]);

  useEffect(() => {
    let unlistenTask: (() => void) | undefined;
    let unlistenAde: (() => void) | undefined;
    let adeLogFlushTimer: number | null = null;
    const pendingAdeLogs = new Map<string, LogLine[]>();

    const flushPendingAdeLogs = () => {
      if (adeLogFlushTimer !== null) {
        window.clearTimeout(adeLogFlushTimer);
        adeLogFlushTimer = null;
      }
      if (pendingAdeLogs.size === 0) return;
      const batch = new Map(pendingAdeLogs);
      pendingAdeLogs.clear();
      setAde((prev) => applyAdeLogBatch(prev, batch));
    };

    const init = async () => {
      const initialAde = await refreshWorkspace();
      try {
        const existingRuns = await workbenchApi.getTaskRuns();
        setRuns(existingRuns);
        if (existingRuns.length > 0) {
          setSelectedRunId(existingRuns[0].runId);
        }
      } catch {
        // ignore initial run list error
      }

      unlistenTask = await workbenchApi.subscribeTaskEvents((evt: TaskStreamEvent) => {
        setRuns((prev) => applyStreamEvent(prev, evt));

        if (evt.type === "runStarted") {
          setSelectedRunId(evt.run.runId);
          setFailedTaskNotice((prev) =>
            prev?.runId === evt.run.runId ? null : prev,
          );
        } else if (evt.type === "runFinished") {
          const finishedRun = runsRef.current.find(
            (r) => r.runId === evt.runId,
          );
          const finishedTaskId = finishedRun?.taskId;
          if (
            evt.status === "failed" &&
            activeSpaceRef.current !== "workbench"
          ) {
            setFailedTaskNotice({
              runId: evt.runId,
              taskName: finishedRun?.taskName ?? finishedTaskId ?? "任务",
            });
          }
          const isSvnTask =
            finishedTaskId === "svn-update" ||
            finishedTaskId === "sync-all" ||
            finishedTaskId === "pipeline-full" ||
            finishedTaskId === "svn-cleanup";
          setTimeout(() => {
            void workbenchApi
              .listWorkspaces()
              .then((wsList) => {
                setWorkspaceList(wsList);
                const next =
                  wsList.snapshots.find(
                    (s) => s.workspaceId === wsList.activeWorkspaceId,
                  ) ?? wsList.snapshots[0];
                if (next) {
                  setSnapshot(next);
                  if (isSvnTask && (next.svn.conflicts?.length ?? 0) > 0) {
                    setSvnBannerDismissed(false);
                  }
                }
              })
              .catch(() => {});
          }, 300);
        }
      });

      unlistenAde = await adeApi.subscribeAdeEvents((evt: AdeStreamEvent) => {
        if (evt.type === "runLogAppended") {
          const bucket = pendingAdeLogs.get(evt.runId);
          if (bucket) {
            bucket.push(evt.line);
          } else {
            pendingAdeLogs.set(evt.runId, [evt.line]);
          }
          if (adeLogFlushTimer === null) {
            adeLogFlushTimer = window.setTimeout(flushPendingAdeLogs, 64);
          }
          return;
        }
        // Flush queued log lines before any lifecycle/snapshot event to preserve strict ordering
        flushPendingAdeLogs();
        setAde((prev) => applyAdeEvent(prev, evt));
        if (evt.type === "runFinished") {
          setTimeout(() => {
            void workbenchApi
              .listWorkspaces()
              .then((wsList) => {
                setWorkspaceList(wsList);
                const next =
                  wsList.snapshots.find(
                    (s) => s.workspaceId === wsList.activeWorkspaceId,
                  ) ?? wsList.snapshots[0];
                if (next) setSnapshot(next);
              })
              .catch(() => {});
          }, 400);
        }
      });

      // Automatically check & update installed Agent CLIs once every time the app opens
      if (
        !startupAutoUpdateTriggeredRef.current &&
        (initialAde?.autoUpdateRuntimes ?? true)
      ) {
        startupAutoUpdateTriggeredRef.current = true;
        void adeApi
          .checkAndUpdateRuntimes({ autoUpdate: true })
          .catch(() => {});
      }
    };

    void init();
    return () => {
      if (adeLogFlushTimer !== null) {
        window.clearTimeout(adeLogFlushTimer);
      }
      unlistenTask?.();
      unlistenAde?.();
    };
  }, [refreshWorkspace]);

  const activeTaskRuns = useMemo(
    () => runs.filter((r) => r.status === "running"),
    [runs],
  );

  const activeAgentRuns = useMemo(
    () =>
      ade.runs.filter(
        (r) => r.status === "running" || r.status === "waiting_quota",
      ),
    [ade.runs],
  );

  const onlineRuntimeCount = useMemo(
    () => ade.runtimes.filter((r) => r.available).length,
    [ade.runtimes],
  );

  const svnConflicts = snapshot?.svn.conflicts ?? [];
  const svnConflictKey = useMemo(
    () => svnConflicts.map((c) => `${c.kind}:${c.path}`).join("\n"),
    [svnConflicts],
  );

  useEffect(() => {
    if (svnConflictKey && svnConflictKey !== prevConflictKeyRef.current) {
      setSvnBannerDismissed(false);
    }
    prevConflictKeyRef.current = svnConflictKey;
  }, [svnConflictKey]);

  const workspaces = workspaceList.workspaces;
  const localWorkspaces = useMemo(
    () => workspaces.filter((w) => w.target.kind === "local"),
    [workspaces],
  );
  const activeLocalWorkspaceId = useMemo(() => {
    if (
      workspaceList.activeWorkspaceId &&
      localWorkspaces.some((w) => w.id === workspaceList.activeWorkspaceId)
    ) {
      return workspaceList.activeWorkspaceId;
    }
    return localWorkspaces[0]?.id ?? null;
  }, [workspaceList.activeWorkspaceId, localWorkspaces]);

  // ---------- Workbench Handlers ----------

  const handleRunTask = useCallback(
    async (taskId: string, params: Record<string, string> = {}) => {
      setErrorBanner(null);
      try {
        const started = await workbenchApi.runTask({
          taskId,
          params,
          workspaceId: activeLocalWorkspaceId,
        });
        setSelectedRunId(started.runId);
        setRuns((prev) =>
          prev.some((r) => r.runId === started.runId) ? prev : [started, ...prev],
        );
      } catch (err) {
        setErrorBanner(String(err));
      }
    },
    [activeLocalWorkspaceId],
  );

  const handleCancelRun = useCallback(async (runId: string) => {
    try {
      await workbenchApi.cancelTask(runId);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleClearFinished = useCallback(() => {
    setRuns((prev) => {
      const remaining = prev.filter((r) => r.status === "running");
      if (selectedRunId && !remaining.some((r) => r.runId === selectedRunId)) {
        setSelectedRunId(remaining[0]?.runId ?? null);
      }
      return remaining;
    });
  }, [selectedRunId]);

  const handleSaveConfig = useCallback(async (config: WorkspaceConfig) => {
    await workbenchApi.updateWorkspaceConfig(config);
    await refreshWorkspace();
  }, [refreshWorkspace]);

  const handleSaveWorkspace = useCallback(
    async (req: SaveWorkspaceRequest) => {
      setErrorBanner(null);
      try {
        const wsList = await workbenchApi.saveWorkspace(req);
        setWorkspaceList(wsList);
        const activeSnap =
          wsList.snapshots.find((s) => s.workspaceId === wsList.activeWorkspaceId) ??
          wsList.snapshots[0] ??
          null;
        if (activeSnap) setSnapshot(activeSnap);
        const nextCat = await workbenchApi.listTasks(
          wsList.activeWorkspaceId ?? undefined,
        );
        setCatalog(nextCat);
      } catch (err) {
        setErrorBanner(String(err));
        throw err;
      }
    },
    [],
  );

  const handleDeleteWorkspace = useCallback(
    async (workspaceId: string) => {
      setErrorBanner(null);
      try {
        const wsList = await workbenchApi.deleteWorkspace(workspaceId);
        setWorkspaceList(wsList);
        setBoardWorkspaceFilter((prev) => (prev === workspaceId ? "all" : prev));
        const activeSnap =
          wsList.snapshots.find((s) => s.workspaceId === wsList.activeWorkspaceId) ??
          wsList.snapshots[0] ??
          null;
        if (activeSnap) setSnapshot(activeSnap);
        const nextCat = await workbenchApi.listTasks(
          wsList.activeWorkspaceId ?? undefined,
        );
        setCatalog(nextCat);
      } catch (err) {
        setErrorBanner(String(err));
      }
    },
    [],
  );

  const handleSelectActiveWorkspace = useCallback(async (workspaceId: string) => {
    setErrorBanner(null);
    try {
      const nextSnap = await workbenchApi.setActiveWorkspace(workspaceId);
      setSnapshot(nextSnap);
      setWorkspaceList((prev) => ({
        ...prev,
        activeWorkspaceId: workspaceId,
        snapshots: prev.snapshots.some((s) => s.workspaceId === nextSnap.workspaceId)
          ? prev.snapshots.map((s) =>
              s.workspaceId === nextSnap.workspaceId ? nextSnap : s,
            )
          : [...prev.snapshots, nextSnap],
      }));
      const nextCat = await workbenchApi.listTasks(workspaceId);
      setCatalog(nextCat);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleOpenBoardForWorkspace = useCallback((workspaceId: string) => {
    setBoardWorkspaceFilter(workspaceId);
    setActiveSpace("board");
  }, []);

  const handleCreateIssueInWorkspace = useCallback((workspaceId: string) => {
    setBoardWorkspaceFilter(workspaceId);
    setPendingCreateWorkspaceId(workspaceId);
    setActiveSpace("board");
  }, []);

  const handleOpenFolder = useCallback(async (path: string) => {
    try {
      await workbenchApi.openPath(path);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  // ---------- ADE Handlers ----------

  const handleCreateIssue = useCallback(async (req: CreateIssueRequest) => {
    setErrorBanner(null);
    try {
      const created = await adeApi.createIssue(req);
      setSelectedIssueId(created.id);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleUpdateIssue = useCallback(async (req: UpdateIssueRequest) => {
    setErrorBanner(null);
    try {
      await adeApi.updateIssue(req);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleArchiveStatusIssues = useCallback(async (status: IssueStatus) => {
    setErrorBanner(null);
    try {
      await adeApi.archiveStatusIssues(status);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleDeleteIssue = useCallback(async (issueId: string) => {
    setErrorBanner(null);
    try {
      await adeApi.deleteIssue(issueId);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleAddComment = useCallback(async (req: AddCommentRequest) => {
    setErrorBanner(null);
    try {
      await adeApi.addComment(req);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleDispatchAgent = useCallback(
    async (
      issueId: string,
      agentId?: string | null,
      promptNote?: string | null,
      freshSession?: boolean,
    ) => {
      setErrorBanner(null);
      try {
        await adeApi.dispatchAgent({
          issueId,
          agentId: agentId ?? null,
          promptNote: promptNote ?? null,
          trigger: "manual",
          freshSession: Boolean(freshSession),
        });
      } catch (err) {
        setErrorBanner(String(err));
      }
    },
    [],
  );

  const handleCancelAgentRun = useCallback(async (runId: string) => {
    setErrorBanner(null);
    try {
      await adeApi.cancelAgentRun(runId);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleResumeWaitingRunNow = useCallback(async (runId: string) => {
    setErrorBanner(null);
    try {
      await adeApi.resumeWaitingRunNow(runId);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleSaveAgent = useCallback(async (req: SaveAgentRequest) => {
    setErrorBanner(null);
    try {
      await adeApi.saveAgent(req);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleDeleteAgent = useCallback(async (agentId: string) => {
    setErrorBanner(null);
    try {
      await adeApi.deleteAgent(agentId);
    } catch (err) {
      setErrorBanner(String(err));
    }
  }, []);

  const handleSetHandoffs = useCallback(
    async (handoffs: Partial<Record<IssueStatus, string>>) => {
      setErrorBanner(null);
      try {
        await adeApi.setHandoffs(handoffs);
      } catch (err) {
        setErrorBanner(String(err));
      }
    },
    [],
  );

  const handleJumpToIssue = useCallback(
    (issueId: string) => {
      const target = ade.issues.find((i) => i.id === issueId);
      if (
        target?.workspaceId &&
        boardWorkspaceFilter !== "all" &&
        boardWorkspaceFilter !== target.workspaceId
      ) {
        setBoardWorkspaceFilter("all");
      }
      setSelectedIssueId(issueId);
      setActiveSpace("board");
    },
    [ade.issues, boardWorkspaceFilter],
  );

  const handleInspectTaskRun = useCallback((runId: string) => {
    setSelectedRunId(runId);
    setFailedTaskNotice(null);
    setActiveSpace("workbench");
  }, []);

  return (
    <div className="flex h-screen flex-col bg-zinc-950 text-zinc-100">
      <TopBar
        snapshot={snapshot}
        localWorkspaces={localWorkspaces}
        activeWorkspaceId={activeLocalWorkspaceId}
        onSelectLocalWorkspace={(id) => void handleSelectActiveWorkspace(id)}
        refreshing={refreshing}
        activeTaskRuns={activeTaskRuns}
        activeAgentRuns={activeAgentRuns}
        onlineRuntimeCount={onlineRuntimeCount}
        runtimeUpdates={ade.runtimeUpdates}
        compileBeforeLaunch={compileBeforeLaunch}
        onToggleCompileBeforeLaunch={toggleCompileBeforeLaunch}
        onRunTask={(id, p) => void handleRunTask(id, p)}
        onCancelTaskRun={(id) => void handleCancelRun(id)}
        onInspectTaskRun={handleInspectTaskRun}
        onRefresh={() => void refreshWorkspace()}
        onOpenFolder={(p) => void handleOpenFolder(p)}
        onOpenSettings={() => setSettingsOpen(true)}
        onJumpToActiveAgentRun={handleJumpToIssue}
        onOpenAgents={() => setActiveSpace("agents")}
        onToggleSvnConflicts={() => setSvnBannerDismissed((v) => !v)}
      />

      {snapshot && svnConflicts.length > 0 && !svnBannerDismissed && (
        <SvnConflictBanner
          projectRoot={snapshot.projectRoot}
          conflicts={svnConflicts}
          refreshing={refreshing}
          onRefresh={() => void refreshWorkspace()}
          onOpenPath={(fullPath) => void handleOpenFolder(fullPath)}
          onDismiss={() => setSvnBannerDismissed(true)}
        />
      )}

      {failedTaskNotice && activeSpace !== "workbench" && (
        <div className="flex items-center justify-between border-b border-rose-500/30 bg-rose-500/10 px-4 py-2 text-xs text-rose-200">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 shrink-0 text-rose-400" />
            <span>任务「{failedTaskNotice.taskName}」执行失败</span>
            <button
              onClick={() => handleInspectTaskRun(failedTaskNotice.runId)}
              className="rounded bg-rose-500/20 px-2 py-0.5 text-[11px] font-medium text-rose-100 ring-1 ring-rose-500/40 transition hover:bg-rose-500/30"
            >
              查看日志
            </button>
          </div>
          <button
            onClick={() => setFailedTaskNotice(null)}
            className="rounded p-0.5 text-rose-300 hover:bg-rose-500/20"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {errorBanner && (
        <div className="flex items-center justify-between border-b border-rose-500/30 bg-rose-500/10 px-4 py-2 text-xs text-rose-200">
          <div className="flex items-center gap-2">
            <AlertTriangle className="h-4 w-4 shrink-0 text-rose-400" />
            <span>{errorBanner}</span>
          </div>
          <button
            onClick={() => setErrorBanner(null)}
            className="rounded p-0.5 text-rose-300 hover:bg-rose-500/20"
          >
            <X className="h-3.5 w-3.5" />
          </button>
        </div>
      )}

      {/* Main ADE Frame: Left Space Rail + Active Workspace */}
      <div className="flex min-h-0 flex-1 overflow-hidden">
        <SpaceRail
          activeSpace={activeSpace}
          onSelectSpace={setActiveSpace}
          workspaceCount={workspaces.length}
          activeAgentRunCount={activeAgentRuns.length}
          activeTaskRunCount={activeTaskRuns.length}
          onlineRuntimeCount={onlineRuntimeCount}
          onOpenSettings={() => setSettingsOpen(true)}
        />

        {activeSpace === "projects" && (
          <ProjectsView
            workspaces={workspaces}
            snapshots={workspaceList.snapshots}
            activeWorkspaceId={workspaceList.activeWorkspaceId}
            ade={ade}
            refreshing={refreshing}
            onRefresh={() => void refreshWorkspace()}
            onSaveWorkspace={handleSaveWorkspace}
            onDeleteWorkspace={handleDeleteWorkspace}
            onActivateLocalWorkspace={handleSelectActiveWorkspace}
            onOpenBoardForWorkspace={handleOpenBoardForWorkspace}
            onOpenIssue={handleJumpToIssue}
            onCreateIssueForWorkspace={handleCreateIssueInWorkspace}
            onOpenFolder={(p) => void handleOpenFolder(p)}
          />
        )}

        {activeSpace === "board" && (
          <BoardView
            ade={ade}
            workspaces={workspaces}
            workspaceFilter={boardWorkspaceFilter}
            onChangeWorkspaceFilter={setBoardWorkspaceFilter}
            pendingCreateWorkspaceId={pendingCreateWorkspaceId}
            onConsumePendingCreate={() => setPendingCreateWorkspaceId(null)}
            onOpenProjects={() => setActiveSpace("projects")}
            projectConfig={snapshot?.projectConfig ?? null}
            selectedIssueId={selectedIssueId}
            onSelectIssue={setSelectedIssueId}
            onCreateIssue={handleCreateIssue}
            onUpdateIssue={handleUpdateIssue}
            onArchiveStatusIssues={handleArchiveStatusIssues}
            onDeleteIssue={handleDeleteIssue}
            onAddComment={handleAddComment}
            onDispatchAgent={handleDispatchAgent}
            onCancelRun={handleCancelAgentRun}
            onResumeWaitingRunNow={handleResumeWaitingRunNow}
          />
        )}

        {activeSpace === "agents" && (
          <AgentsView
            ade={ade}
            workspaces={workspaces}
            refreshing={refreshing}
            onRefresh={() => void refreshWorkspace()}
            onSaveAgent={handleSaveAgent}
            onDeleteAgent={handleDeleteAgent}
            onSetHandoffs={handleSetHandoffs}
            onOpenIssue={handleJumpToIssue}
            onOpenProjects={() => setActiveSpace("projects")}
          />
        )}

        {activeSpace === "workbench" && (
          <div className="grid min-h-0 flex-1 grid-cols-1 lg:grid-cols-[620px_minmax(0,1fr)] xl:grid-cols-[700px_minmax(0,1fr)]">
            <main className="flex min-h-0 flex-col gap-5 overflow-hidden p-4">
              <QuickActions
                snapshot={snapshot}
                activeRuns={activeTaskRuns}
                compileBeforeLaunch={compileBeforeLaunch}
                onToggleCompileBeforeLaunch={toggleCompileBeforeLaunch}
                onRunTask={(id, p) => void handleRunTask(id, p)}
                onCancelRun={(id) => void handleCancelRun(id)}
                onShowSvnConflicts={() => setSvnBannerDismissed(false)}
              />

              <TaskCatalog
                tasks={catalog.tasks}
                discoveredBats={catalog.discoveredBats}
                activeRuns={activeTaskRuns}
                onRunTask={(id, p) => void handleRunTask(id, p)}
                onCancelRun={(id) => void handleCancelRun(id)}
              />
            </main>

            <div className="min-h-0 overflow-hidden">
              <TerminalPanel
                runs={runs}
                selectedRunId={selectedRunId}
                onSelectRun={setSelectedRunId}
                onCancelRun={(id) => void handleCancelRun(id)}
                onClearFinished={handleClearFinished}
              />
            </div>
          </div>
        )}
      </div>

      {settingsOpen && snapshot && (
        <SettingsModal
          snapshot={snapshot}
          onClose={() => setSettingsOpen(false)}
          onSave={handleSaveConfig}
          onOpenProjects={() => setActiveSpace("projects")}
        />
      )}
    </div>
  );
}

function applyStreamEvent(
  runs: TaskRunSummary[],
  evt: TaskStreamEvent,
): TaskRunSummary[] {
  switch (evt.type) {
    case "runStarted": {
      if (runs.some((r) => r.runId === evt.run.runId)) {
        return runs;
      }
      return [evt.run, ...runs].slice(0, 30);
    }
    case "stepChanged": {
      return runs.map((r) =>
        r.runId === evt.runId
          ? {
              ...r,
              currentStep: evt.stepIndex,
              totalSteps: evt.totalSteps,
              currentStepLabel: evt.label,
            }
          : r,
      );
    }
    case "logAppended": {
      return runs.map((r) => {
        if (r.runId !== evt.runId) return r;
        const nextLogs =
          r.logs.length >= MAX_CLIENT_LOGS
            ? [...r.logs.slice(r.logs.length - MAX_CLIENT_LOGS + 1), evt.line]
            : [...r.logs, evt.line];
        return { ...r, logs: nextLogs };
      });
    }
    case "runFinished": {
      return runs.map((r) =>
        r.runId === evt.runId
          ? {
              ...r,
              status: evt.status,
              exitCode: evt.exitCode,
              endedAtMs: evt.endedAtMs,
            }
          : r,
      );
    }
  }
}

function applyAdeLogBatch(
  prev: AdeSnapshot,
  batch: Map<string, LogLine[]>,
): AdeSnapshot {
  if (batch.size === 0) return prev;
  let changed = false;
  const nextRuns = prev.runs.map((r) => {
    const incoming = batch.get(r.runId);
    if (!incoming || incoming.length === 0) return r;
    changed = true;
    const total = r.logs.length + incoming.length;
    const nextLogs =
      total > 3000
        ? [...r.logs.slice(Math.max(0, total - 3000)), ...incoming].slice(-3000)
        : [...r.logs, ...incoming];
    return { ...r, logs: nextLogs };
  });
  return changed ? { ...prev, runs: nextRuns } : prev;
}

function applyAdeEvent(prev: AdeSnapshot, evt: AdeStreamEvent): AdeSnapshot {
  switch (evt.type) {
    case "snapshotUpdated":
      return evt.snapshot;
    case "runStarted": {
      if (prev.runs.some((r) => r.runId === evt.run.runId)) {
        return prev;
      }
      return {
        ...prev,
        runs: [evt.run, ...prev.runs].slice(0, 60),
      };
    }
    case "runLogAppended": {
      return {
        ...prev,
        runs: prev.runs.map((r) => {
          if (r.runId !== evt.runId) return r;
          const nextLogs =
            r.logs.length >= 3000
              ? [...r.logs.slice(r.logs.length - 2999), evt.line]
              : [...r.logs, evt.line];
          return { ...r, logs: nextLogs };
        }),
      };
    }
    case "runQuotaWaiting": {
      return {
        ...prev,
        runs: prev.runs.map((r) =>
          r.runId === evt.runId
            ? {
                ...r,
                status: "waiting_quota",
                quotaWait: evt.quotaWait,
              }
            : r,
        ),
      };
    }
    case "runResumed": {
      return {
        ...prev,
        runs: prev.runs.map((r) =>
          r.runId === evt.runId
            ? {
                ...r,
                status: "running",
                quotaWait: null,
              }
            : r,
        ),
      };
    }
    case "runFinished": {
      return {
        ...prev,
        runs: prev.runs.map((r) =>
          r.runId === evt.runId
            ? {
                ...r,
                status: evt.status,
                exitCode: evt.exitCode,
                endedAtMs: evt.endedAtMs,
                changedFiles: evt.changedFiles,
                summary: evt.summary,
                quotaWait: null,
              }
            : r,
        ),
      };
    }
    case "runtimeUpdatesChanged": {
      return {
        ...prev,
        runtimeUpdates: evt.runtimeUpdates,
        autoUpdateRuntimes: evt.autoUpdateRuntimes,
      };
    }
  }
}

export default App;
