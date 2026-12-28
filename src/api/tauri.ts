import { invoke } from "@tauri-apps/api/core";
import { listen, type UnlistenFn } from "@tauri-apps/api/event";
import { message, open as openDialog } from "@tauri-apps/plugin-dialog";
import type { FileReference } from "../components/ade/fileReference";

import type {
  ProjectConfig,
  RunTaskRequest,
  SaveWorkspaceRequest,
  TaskCatalogResponse,
  TaskRunSummary,
  TaskStreamEvent,
  WorkspaceConfig,
  WorkspaceEntry,
  WorkspaceListResponse,
  WorkspaceSnapshot,
} from "../types";

export type ViewerTarget = FileReference & { runId?: string; workspaceId?: string };
export interface Preview {
  name: string;
  size: number;
  path: string;
  source: "local" | "picked" | "cached" | "temp" | "import" | "download";
  kind: "markdown" | "text" | "image" | "pdf" | "binary";
  content: string | null;
}

export function showDocument(target: ViewerTarget | null) {
  window.dispatchEvent(new CustomEvent("megacook:document", { detail: target }));
}

export function isTauriRuntime(): boolean {
  return typeof window !== "undefined" && "__TAURI_INTERNALS__" in window;
}

// ---------- Browser preview fallback (when running `npm run dev` outside Tauri) ----------
let mockListeners: Array<(evt: TaskStreamEvent) => void> = [];
let mockRunCounter = 1;
const mockRuns: TaskRunSummary[] = [];

const mockProjectConfig: ProjectConfig = {
  appTitle: "MegaCook",
  projectName: "MyProject",
  issuePrefix: "TASK",
  remoteRunsDir: ".megacook-runs",
  defaultProjectCandidates: [],
  presetLabels: [
    "Feature",
    "Bug",
    "Refactor",
    "TypeScript",
    "Backend",
    "UI",
    "Config",
    "Review",
  ],
  defaults: {
    coderName: "Coder",
    coderRole: "主力开发 Agent",
    reviewerName: "Code Reviewer",
    reviewerRole: "代码评审与质量审计 Agent",
    coderInstructions: "",
    defaultInstructions: "",
    sampleIssues: [],
  },
  engine: {
    enabled: null,
    uprojectFile: null,
    editorTarget: null,
    gameTarget: null,
    serverTarget: null,
    engineCandidates: [],
    typescriptDir: "TypeScript",
    typeDefFile: "Typing/ue/ue.d.ts",
    tsVersionsFile: null,
    editorTypingEndpoint: null,
    editorTypingPayload: null,
  },
  vcs: {
    svnAutoExcludePluginWin64: false,
  },
  guardrails: {
    protectedPathFragments: [],
  },
  runtimes: {
    cliCandidates: {},
    npmRegistryByScope: {},
    remoteUpdateCommands: {},
  },
  customTasks: [],
};

const mockWorkspaces: WorkspaceEntry[] = [
  {
    id: "ws-default",
    name: "MyProject",
    color: "sky",
    pinned: true,
    target: {
      kind: "local",
      rootPath: "C:\\Projects\\MyProject",
      ueRootOverride: null,
      projectConfigPath: null,
    },
    createdAtMs: Date.now() - 86400_000,
    lastUsedAtMs: Date.now(),
  },
];
let mockActiveWorkspaceId = "ws-default";

const mockSnapshot: WorkspaceSnapshot = {
  workspaceId: "ws-default",
  workspaceName: "MyProject",
  workspaceColor: "sky",
  workspaceTarget: mockWorkspaces[0].target,
  projectRoot: "C:\\Projects\\MyProject",
  uprojectName: "MyProject.uproject",
  ueRoot: "C:\\UnrealEngine",
  ueAutoDetected: true,
  engineAssociation: "{00000000-0000-0000-0000-000000000000}",
  health: {
    hasUproject: true,
    hasUnrealEditor: true,
    hasUbt: true,
    hasTsPackage: true,
    hasGit: true,
    hasSvn: false,
    editorRunning: false,
  },
  git: {
    available: true,
    branch: "main",
    shortSha: "a1b2c3d",
    lastSubject: "浏览器预览模式（请在 Tauri 桌面端运行以执行真实命令）",
    dirtyCount: 2,
  },
  svn: {
    available: false,
    revision: "",
    url: "",
    lastAuthor: "",
    lastDate: "",
    conflicts: [],
  },
  projectConfig: mockProjectConfig,
  projectConfigSource: null,
};

const mockCatalog: TaskCatalogResponse = {
  tasks: [
    {
      id: "sync-all",
      name: "拉取代码 (Git)",
      description: "在项目根目录执行 git pull --autostash 同步代码仓库",
      category: "core",
      mode: "foreground",
      sourceBat: null,
      commandPreview: "git pull --autostash --no-edit",
      conflictGroup: "vcs",
      requiresUe: false,
      params: [],
      stepLabels: ["拉取 Git (autostash)"],
    },
    {
      id: "git-pull",
      name: "拉取 Git",
      description: "在项目根目录执行 git pull --autostash 同步代码仓库",
      category: "core",
      mode: "foreground",
      sourceBat: null,
      commandPreview: "git pull --autostash --no-edit",
      conflictGroup: "vcs",
      requiresUe: false,
      params: [],
      stepLabels: ["拉取 Git"],
    },
    {
      id: "build-editor",
      name: "编译 Editor",
      description: "调用 UnrealBuildTool 编译 MyProjectEditor (Win64 Development) 及 ShaderCompileWorker",
      category: "core",
      mode: "foreground",
      sourceBat: null,
      commandPreview:
        'UnrealBuildTool.exe -Target="MyProjectEditor Win64 Development" -Project="C:\\Projects\\MyProject\\MyProject.uproject"',
      conflictGroup: "ue-build",
      requiresUe: true,
      params: [],
      stepLabels: ["编译 MyProjectEditor & ShaderCompileWorker"],
    },
    {
      id: "build-ts",
      name: "编译 TypeScript",
      description: "在 TypeScript 目录执行 npm run build",
      category: "core",
      mode: "foreground",
      sourceBat: null,
      commandPreview: "npm.cmd run build (in TypeScript/)",
      conflictGroup: "ts-build",
      requiresUe: false,
      params: [],
      stepLabels: ["编译 TypeScript"],
    },
    {
      id: "launch-editor",
      name: "启动 Editor",
      description: "直接启动 UnrealEditor 打开 MyProject.uproject（自动使用已解析引擎路径）",
      category: "core",
      mode: "detached",
      sourceBat: null,
      commandPreview:
        '"C:\\UnrealEngine\\Engine\\Binaries\\Win64\\UnrealEditor.exe" "C:\\Projects\\MyProject\\MyProject.uproject"',
      conflictGroup: null,
      requiresUe: true,
      params: [
        {
          key: "compile",
          label: "启动前先编译 Editor (UBT)",
          placeholder: "",
          defaultValue: "false",
          kind: "boolean",
        },
        {
          key: "extraArgs",
          label: "附加启动参数",
          placeholder: "例如 -windowed",
          defaultValue: "",
          kind: "text",
        },
      ],
      stepLabels: ["启动 UnrealEditor"],
    },
    {
      id: "pipeline-full",
      name: "一键开工（同步 → 编译 Editor → 编译 TS → 启动）",
      description: "拉取 Git(autostash)，编译 Editor，编译 TS 并启动编辑器",
      category: "pipeline",
      mode: "foreground",
      sourceBat: null,
      commandPreview:
        "git pull --autostash → UBT MyProjectEditor → npm run build → UnrealEditor.exe",
      conflictGroup: "pipeline",
      requiresUe: true,
      params: [],
      stepLabels: [
        "拉取 Git (autostash)",
        "编译 MyProjectEditor",
        "编译 TypeScript",
        "启动 UnrealEditor",
      ],
    },
  ],
  discoveredBats: [],
};

function emitMock(evt: TaskStreamEvent) {
  mockListeners.forEach((cb) => cb(evt));
}

// ---------- Unified Public API ----------
export const workbenchApi = {
  async listWorkspaces(): Promise<WorkspaceListResponse> {
    if (!isTauriRuntime()) {
      return {
        activeWorkspaceId: mockActiveWorkspaceId,
        workspaces: structuredClone(mockWorkspaces),
        snapshots: mockWorkspaces.map((w) => ({
          ...structuredClone(mockSnapshot),
          workspaceId: w.id,
          workspaceName: w.name,
          workspaceColor: w.color,
          workspaceTarget: structuredClone(w.target),
          projectRoot: w.target.kind === "local" ? w.target.rootPath : "",
        })),
      };
    }
    return invoke<WorkspaceListResponse>("list_workspaces");
  },

  async saveWorkspace(request: SaveWorkspaceRequest): Promise<WorkspaceListResponse> {
    if (!isTauriRuntime()) {
      const now = Date.now();
      const target = request.target;
      const derivedName =
        request.name?.trim() ||
        (target.kind === "local"
          ? target.rootPath.split(/[\\/]/).filter(Boolean).pop() || "本地项目"
          : target.kind === "ssh"
            ? target.host
            : target.label || target.envId || "Codex Cloud");
      if (request.id) {
        const idx = mockWorkspaces.findIndex((w) => w.id === request.id);
        if (idx >= 0) {
          mockWorkspaces[idx] = {
            ...mockWorkspaces[idx],
            name: derivedName,
            color: request.color || mockWorkspaces[idx].color,
            pinned: request.pinned ?? mockWorkspaces[idx].pinned,
            target,
            lastUsedAtMs: now,
          };
          if (request.activate) mockActiveWorkspaceId = request.id;
        }
      } else {
        const id = `ws-${mockWorkspaces.length + 1}-${now % 10000}`;
        mockWorkspaces.push({
          id,
          name: derivedName,
          color: request.color || "emerald",
          pinned: request.pinned ?? false,
          target,
          createdAtMs: now,
          lastUsedAtMs: now,
        });
        if (request.activate) mockActiveWorkspaceId = id;
      }
      return this.listWorkspaces();
    }
    return invoke<WorkspaceListResponse>("save_workspace", { request });
  },

  async deleteWorkspace(workspaceId: string): Promise<WorkspaceListResponse> {
    if (!isTauriRuntime()) {
      if (mockWorkspaces.length <= 1) throw new Error("至少保留一个项目");
      const idx = mockWorkspaces.findIndex((w) => w.id === workspaceId);
      if (idx >= 0) mockWorkspaces.splice(idx, 1);
      if (mockActiveWorkspaceId === workspaceId) {
        mockActiveWorkspaceId = mockWorkspaces[0].id;
      }
      return this.listWorkspaces();
    }
    return invoke<WorkspaceListResponse>("delete_workspace", { workspaceId });
  },

  async setActiveWorkspace(workspaceId: string): Promise<WorkspaceSnapshot> {
    if (!isTauriRuntime()) {
      mockActiveWorkspaceId = workspaceId;
      return this.getWorkspaceSnapshot(workspaceId);
    }
    return invoke<WorkspaceSnapshot>("set_active_workspace", { workspaceId });
  },

  async getWorkspaceSnapshot(workspaceId?: string | null): Promise<WorkspaceSnapshot> {
    if (!isTauriRuntime()) {
      const target =
        mockWorkspaces.find((w) => w.id === (workspaceId || mockActiveWorkspaceId)) ??
        mockWorkspaces[0];
      return {
        ...structuredClone(mockSnapshot),
        workspaceId: target.id,
        workspaceName: target.name,
        workspaceColor: target.color,
        workspaceTarget: structuredClone(target.target),
        projectRoot: target.target.kind === "local" ? target.target.rootPath : "",
      };
    }
    return invoke<WorkspaceSnapshot>("get_workspace_snapshot", {
      workspaceId: workspaceId ?? null,
    });
  },

  async updateWorkspaceConfig(config: WorkspaceConfig): Promise<WorkspaceSnapshot> {
    if (!isTauriRuntime()) {
      if (config.projectRoot) mockSnapshot.projectRoot = config.projectRoot;
      if (config.projectConfigPath !== undefined) {
        mockSnapshot.projectConfigSource = config.projectConfigPath || null;
      }
      if (config.ueRootOverride) {
        mockSnapshot.ueRoot = config.ueRootOverride;
        mockSnapshot.ueAutoDetected = false;
      } else {
        mockSnapshot.ueRoot = "C:\\UnrealEngine";
        mockSnapshot.ueAutoDetected = true;
      }
      return structuredClone(mockSnapshot);
    }
    return invoke<WorkspaceSnapshot>("update_workspace_config", { config });
  },

  async listTasks(workspaceId?: string | null): Promise<TaskCatalogResponse> {
    if (!isTauriRuntime()) return structuredClone(mockCatalog);
    return invoke<TaskCatalogResponse>("list_tasks", {
      workspaceId: workspaceId ?? null,
    });
  },

  async runTask(request: RunTaskRequest): Promise<TaskRunSummary> {
    if (!isTauriRuntime()) {
      const task =
        mockCatalog.tasks.find((t) => t.id === request.taskId) ??
        mockCatalog.discoveredBats.find((t) => t.id === request.taskId);
      const runId = `mock-${mockRunCounter++}`;
      const now = Date.now();
      const summary: TaskRunSummary = {
        runId,
        taskId: request.taskId,
        taskName: task?.name ?? request.taskId,
        status: "running",
        startedAtMs: now,
        endedAtMs: null,
        exitCode: null,
        currentStep: 0,
        totalSteps: task?.stepLabels.length ?? 1,
        currentStepLabel: task?.stepLabels[0] ?? "执行中",
        logs: [],
      };
      mockRuns.unshift(summary);
      emitMock({ type: "runStarted", run: structuredClone(summary) });
      setTimeout(() => {
        emitMock({
          type: "logAppended",
          runId,
          line: {
            seq: 1,
            timestampMs: Date.now(),
            stream: "system",
            text: `[预览模式] 模拟执行 ${summary.taskName}（实际执行需在 Tauri 窗口中运行）`,
          },
        });
      }, 150);
      setTimeout(() => {
        const endStatus = task?.mode === "detached" ? "launched" : "succeeded";
        emitMock({
          type: "runFinished",
          runId,
          status: endStatus,
          exitCode: 0,
          endedAtMs: Date.now(),
        });
      }, 900);
      return summary;
    }
    return invoke<TaskRunSummary>("run_task", { request });
  },

  async cancelTask(runId: string): Promise<void> {
    if (!isTauriRuntime()) {
      emitMock({
        type: "runFinished",
        runId,
        status: "cancelled",
        exitCode: null,
        endedAtMs: Date.now(),
      });
      return;
    }
    return invoke<void>("cancel_task", { runId });
  },

  async getTaskRuns(): Promise<TaskRunSummary[]> {
    if (!isTauriRuntime()) return structuredClone(mockRuns);
    return invoke<TaskRunSummary[]>("get_task_runs");
  },

  async openWorkspaceFile(
    file: { path: string; line?: number; column?: number },
    cloudRunId?: string,
    workspaceId?: string | null,
  ): Promise<void> {
    if (!isTauriRuntime()) {
      window.alert("请在 MegaCook 桌面端打开本地文件。");
      return;
    }
    try {
      if (cloudRunId || /\.(?:md|markdown|mdown|mkd)$/i.test(file.path)) {
        showDocument({
          ...file,
          runId: cloudRunId,
          workspaceId: workspaceId ?? undefined,
        });
      } else {
        await invoke<void>("open_workspace_file", {
          ...file,
          workspaceId: workspaceId ?? null,
        });
      }
    } catch (error) {
      await message(String(error), { title: "无法打开文件", kind: "error" });
    }
  },

  async readDocument(target: ViewerTarget | null, action: "download" | "export" | "import" | "thread" = "download") {
    if (target?.runId) {
      return invoke<Preview | null>("open_cloud_file", {
        runId: target.runId, path: target.path, action,
      });
    }
    return invoke<Preview | null>("preview_document", {
      path: target?.path ?? null,
      action: target ? "preview" : "pick",
      workspaceId: target?.workspaceId ?? null,
    });
  },

  async saveDocument(path: string) {
    await invoke("preview_document", { path, action: "save" });
  },

  async openPath(path: string): Promise<void> {
    if (!isTauriRuntime()) return;
    return invoke<void>("open_path", { path });
  },

  async pickDirectory(title: string, defaultPath?: string): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const selected = await openDialog({
      directory: true,
      multiple: false,
      title,
      defaultPath,
    });
    return typeof selected === "string" ? selected : null;
  },

  async pickFile(
    title: string,
    defaultPath?: string,
    filters?: Array<{ name: string; extensions: string[] }>,
  ): Promise<string | null> {
    if (!isTauriRuntime()) return null;
    const selected = await openDialog({
      directory: false,
      multiple: false,
      title,
      defaultPath,
      filters,
    });
    return typeof selected === "string" ? selected : null;
  },

  async subscribeTaskEvents(
    handler: (event: TaskStreamEvent) => void,
  ): Promise<UnlistenFn> {
    if (!isTauriRuntime()) {
      mockListeners.push(handler);
      return () => {
        mockListeners = mockListeners.filter((fn) => fn !== handler);
      };
    }
    return listen<TaskStreamEvent>("task-event", (evt) => {
      handler(evt.payload);
    });
  },
};
