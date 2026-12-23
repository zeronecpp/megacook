import { useState } from "react";
import {
  CheckCircle2,
  FileJson,
  FolderSearch,
  RotateCcw,
  X,
  XCircle,
} from "lucide-react";
import type { WorkspaceConfig, WorkspaceSnapshot } from "../types";
import { workbenchApi } from "../api/tauri";

interface SettingsModalProps {
  snapshot: WorkspaceSnapshot;
  onClose: () => void;
  onSave: (config: WorkspaceConfig) => Promise<void>;
}

export function SettingsModal({ snapshot, onClose, onSave }: SettingsModalProps) {
  const [projectRoot, setProjectRoot] = useState(snapshot.projectRoot);
  const [ueOverride, setUeOverride] = useState(
    snapshot.ueAutoDetected ? "" : snapshot.ueRoot,
  );
  const [projectConfigPath, setProjectConfigPath] = useState(
    snapshot.projectConfigSource &&
      !snapshot.projectConfigSource.endsWith(".megacook.json") &&
      !snapshot.projectConfigSource.endsWith("project.config.json")
      ? snapshot.projectConfigSource
      : "",
  );
  const [saving, setSaving] = useState(false);

  const pickDir = async (
    title: string,
    current: string,
    setter: (v: string) => void,
  ) => {
    const picked = await workbenchApi.pickDirectory(title, current || undefined);
    if (picked) setter(picked);
  };

  const pickConfigFile = async () => {
    const picked = await workbenchApi.pickFile(
      "选择项目配置文件 (.json)",
      projectConfigPath || projectRoot || undefined,
      [{ name: "JSON Config", extensions: ["json"] }],
    );
    if (picked) setProjectConfigPath(picked);
  };

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setSaving(true);
    try {
      await onSave({
        projectRoot: projectRoot.trim() || null,
        ueRootOverride: ueOverride.trim() || null,
        projectConfigPath: projectConfigPath.trim() || null,
      });
      onClose();
    } finally {
      setSaving(false);
    }
  };

  const tsDir = snapshot.projectConfig?.engine?.typescriptDir || "TypeScript";
  const healthItems = [
    {
      label: snapshot.uprojectName ?? "*.uproject",
      ok: snapshot.health.hasUproject,
    },
    { label: "UnrealEditor.exe", ok: snapshot.health.hasUnrealEditor },
    { label: "UnrealBuildTool.exe", ok: snapshot.health.hasUbt },
    { label: `${tsDir}/package.json`, ok: snapshot.health.hasTsPackage },
    { label: "Git 仓库 (.git)", ok: snapshot.health.hasGit },
    { label: "SVN 工作副本 (.svn)", ok: snapshot.health.hasSvn },
  ];

  return (
    <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
      <form
        onSubmit={handleSubmit}
        className="w-full max-w-lg rounded-2xl border border-zinc-800 bg-zinc-950 p-5 shadow-2xl"
      >
        <div className="flex items-start justify-between gap-3">
          <div>
            <h2 className="text-sm font-semibold text-zinc-100">
              工作区与项目配置
            </h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              自动识别项目根目录下 .megacook.json 及 *.uproject 引擎关联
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

        <div className="mt-4 space-y-4">
          {/* Project Root */}
          <div className="space-y-1.5">
            <label className="text-xs font-medium text-zinc-300">
              项目根目录
            </label>
            <div className="flex gap-2">
              <input
                type="text"
                value={projectRoot}
                onChange={(e) => setProjectRoot(e.target.value)}
                placeholder="例如 C:\Projects\MyProject"
                className="flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
              />
              <button
                type="button"
                onClick={() =>
                  pickDir("选择项目根目录", projectRoot, setProjectRoot)
                }
                className="flex items-center gap-1.5 rounded-lg bg-zinc-800 px-3 text-xs text-zinc-200 hover:bg-zinc-700"
              >
                <FolderSearch className="h-3.5 w-3.5" />
                浏览
              </button>
            </div>
          </div>

          {/* Project Config JSON */}
          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <label className="text-xs font-medium text-zinc-300">
                项目配置文件（可选，覆盖 .megacook.json）
              </label>
              {projectConfigPath && (
                <button
                  type="button"
                  onClick={() => setProjectConfigPath("")}
                  className="flex items-center gap-1 text-[11px] text-sky-400 hover:text-sky-300"
                >
                  <RotateCcw className="h-3 w-3" />
                  使用默认发现
                </button>
              )}
            </div>
            <div className="flex gap-2">
              <input
                type="text"
                value={projectConfigPath}
                onChange={(e) => setProjectConfigPath(e.target.value)}
                placeholder="留空则自动加载 <项目根目录>/.megacook.json"
                className="flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-500"
              />
              <button
                type="button"
                onClick={() => void pickConfigFile()}
                className="flex items-center gap-1.5 rounded-lg bg-zinc-800 px-3 text-xs text-zinc-200 hover:bg-zinc-700"
              >
                <FileJson className="h-3.5 w-3.5" />
                选择
              </button>
            </div>
            <p className="truncate font-mono text-[11px] text-zinc-500">
              当前配置来源:{" "}
              {snapshot.projectConfigSource ?? "内置通用默认配置（可放置 .megacook.json 自定义）"}
            </p>
          </div>

          {/* UE Override */}
          <div className="space-y-1.5">
            <div className="flex items-center justify-between">
              <label className="text-xs font-medium text-zinc-300">
                UnrealEngine 根目录覆盖（可选）
              </label>
              {ueOverride && (
                <button
                  type="button"
                  onClick={() => setUeOverride("")}
                  className="flex items-center gap-1 text-[11px] text-sky-400 hover:text-sky-300"
                >
                  <RotateCcw className="h-3 w-3" />
                  恢复自动检测
                </button>
              )}
            </div>
            <div className="flex gap-2">
              <input
                type="text"
                value={ueOverride}
                onChange={(e) => setUeOverride(e.target.value)}
                placeholder={
                  snapshot.ueRoot
                    ? `留空自动检测（当前: ${snapshot.ueRoot}）`
                    : "留空自动检测（非 UE 项目可不填）"
                }
                className="flex-1 rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-2 font-mono text-xs text-zinc-100 placeholder-zinc-500 outline-none focus:border-sky-500"
              />
              <button
                type="button"
                onClick={() =>
                  pickDir(
                    "选择 UnrealEngine 根目录",
                    ueOverride || snapshot.ueRoot,
                    setUeOverride,
                  )
                }
                className="flex items-center gap-1.5 rounded-lg bg-zinc-800 px-3 text-xs text-zinc-200 hover:bg-zinc-700"
              >
                <FolderSearch className="h-3.5 w-3.5" />
                浏览
              </button>
            </div>
            {snapshot.engineAssociation && (
              <p className="font-mono text-[11px] text-zinc-500">
                EngineAssociation: {snapshot.engineAssociation}
              </p>
            )}
          </div>

          {/* Environment Health Checklist */}
          <div className="rounded-xl border border-zinc-800/80 bg-zinc-900/50 p-3">
            <div className="mb-2 text-[11px] font-medium text-zinc-400">
              当前环境检测
            </div>
            <div className="grid grid-cols-2 gap-2">
              {healthItems.map((item) => (
                <div
                  key={item.label}
                  className="flex items-center gap-1.5 text-xs"
                >
                  {item.ok ? (
                    <CheckCircle2 className="h-3.5 w-3.5 shrink-0 text-emerald-400" />
                  ) : (
                    <XCircle className="h-3.5 w-3.5 shrink-0 text-zinc-600" />
                  )}
                  <span className={item.ok ? "text-zinc-300" : "text-zinc-500"}>
                    {item.label}
                  </span>
                </div>
              ))}
            </div>
          </div>
        </div>

        <div className="mt-5 flex justify-end gap-2">
          <button
            type="button"
            onClick={onClose}
            className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
          >
            取消
          </button>
          <button
            type="submit"
            disabled={saving}
            className="rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400 disabled:opacity-50"
          >
            {saving ? "保存中..." : "保存配置"}
          </button>
        </div>
      </form>
    </div>
  );
}
