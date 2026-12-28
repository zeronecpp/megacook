import { useEffect, useState } from "react";
import {
  Check,
  CheckCircle2,
  FileJson,
  FolderCog,
  FolderSearch,
  Minus,
  Palette,
  Plus,
  RotateCcw,
  Sparkles,
  Type,
  X,
  XCircle,
} from "lucide-react";
import {
  ACCENT_OPTIONS,
  CODE_FONT_SIZE_MAX,
  CODE_FONT_SIZE_MIN,
  DEFAULT_APPEARANCE,
  FONT_FAMILY_OPTIONS,
  FONT_SIZE_MAX,
  FONT_SIZE_MIN,
  FONT_SIZE_PRESETS,
  THEME_OPTIONS,
  getAppearance,
  resetAppearance,
  subscribeAppearance,
  updateAppearance,
  type AppearanceSettings,
} from "../appearance";
import type { WorkspaceConfig, WorkspaceSnapshot } from "../types";
import { workbenchApi } from "../api/tauri";

type SettingsTab = "workspace" | "appearance";

interface SettingsModalProps {
  snapshot: WorkspaceSnapshot;
  initialTab?: SettingsTab;
  onClose: () => void;
  onSave: (config: WorkspaceConfig) => Promise<void>;
  onOpenProjects?: () => void;
}

const CODE_SIZE_PRESETS = [12, 14, 16, 18];

export function SettingsModal({
  snapshot,
  initialTab = "workspace",
  onClose,
  onSave,
  onOpenProjects,
}: SettingsModalProps) {
  const [activeTab, setActiveTab] = useState<SettingsTab>(initialTab);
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
  const [appearance, setAppearance] = useState<AppearanceSettings>(() =>
    getAppearance(),
  );

  useEffect(() => {
    return subscribeAppearance(setAppearance);
  }, []);

  useEffect(() => {
    const onKeyDown = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKeyDown);
    return () => window.removeEventListener("keydown", onKeyDown);
  }, [onClose]);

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

  const isDefaultAppearance =
    appearance.fontSize === DEFAULT_APPEARANCE.fontSize &&
    appearance.codeFontSize === DEFAULT_APPEARANCE.codeFontSize &&
    appearance.theme === DEFAULT_APPEARANCE.theme &&
    appearance.accent === DEFAULT_APPEARANCE.accent &&
    appearance.fontFamily === DEFAULT_APPEARANCE.fontFamily &&
    appearance.reduceMotion === DEFAULT_APPEARANCE.reduceMotion;

  const fontScalePercent = Math.round((appearance.fontSize / 16) * 100);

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
    <div
      className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs"
      onMouseDown={(e) => {
        if (e.target === e.currentTarget) onClose();
      }}
    >
      <div className="flex max-h-[88vh] w-full max-w-xl flex-col overflow-hidden rounded-2xl border border-zinc-800 bg-zinc-950 shadow-2xl">
        {/* Header & Tab Navigation */}
        <div className="shrink-0 border-b border-zinc-800/90 px-5 pt-4 pb-3">
          <div className="flex items-start justify-between gap-3">
            <div>
              <h2 className="text-sm font-semibold text-zinc-100">设置</h2>
              <p className="mt-0.5 text-xs text-zinc-400">
                {activeTab === "workspace"
                  ? "自动识别项目根目录下 .megacook.json 及 *.uproject 引擎关联"
                  : "调整字号、配色主题与界面视觉，所有更改实时生效并自动保存"}
              </p>
            </div>
            <button
              type="button"
              onClick={onClose}
              className="rounded-md p-1 text-zinc-500 transition hover:bg-zinc-800 hover:text-zinc-200"
              aria-label="关闭设置"
            >
              <X className="h-4 w-4" />
            </button>
          </div>

          <div
            role="tablist"
            className="mt-3.5 inline-flex rounded-xl border border-zinc-800 bg-zinc-900/70 p-1"
          >
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "workspace"}
              onClick={() => setActiveTab("workspace")}
              className={`flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                activeTab === "workspace"
                  ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                  : "text-zinc-400 hover:text-zinc-200"
              }`}
            >
              <FolderCog className="h-3.5 w-3.5" />
              工作区与项目
            </button>
            <button
              type="button"
              role="tab"
              aria-selected={activeTab === "appearance"}
              onClick={() => setActiveTab("appearance")}
              className={`flex items-center gap-1.5 rounded-lg px-3 py-1.5 text-xs font-medium transition ${
                activeTab === "appearance"
                  ? "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/35"
                  : "text-zinc-400 hover:text-zinc-200"
              }`}
            >
              <Palette className="h-3.5 w-3.5" />
              外观
            </button>
          </div>
        </div>

        {/* Workspace Tab */}
        {activeTab === "workspace" && (
          <form
            onSubmit={handleSubmit}
            className="flex min-h-0 flex-1 flex-col"
          >
            <div className="min-h-0 flex-1 space-y-4 overflow-y-auto px-5 py-4">
              {onOpenProjects && (
                <div className="flex items-center justify-between gap-2 rounded-xl border border-sky-500/25 bg-sky-500/[0.06] px-3 py-2 text-xs text-zinc-300">
                  <span>
                    当前编辑默认本地工作空间
                    {snapshot.workspaceName ? `「${snapshot.workspaceName}」` : ""}
                    ；如需管理多项目、SSH 或 Codex Cloud，请前往项目视图。
                  </span>
                  <button
                    type="button"
                    onClick={() => {
                      onClose();
                      onOpenProjects();
                    }}
                    className="shrink-0 rounded-md bg-sky-500/15 px-2.5 py-1 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35 hover:bg-sky-500/25"
                  >
                    多项目管理 →
                  </button>
                </div>
              )}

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
                  {snapshot.projectConfigSource ??
                    "内置通用默认配置（可放置 .megacook.json 自定义）"}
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
                      <span
                        className={item.ok ? "text-zinc-300" : "text-zinc-500"}
                      >
                        {item.label}
                      </span>
                    </div>
                  ))}
                </div>
              </div>
            </div>

            <div className="flex shrink-0 justify-end gap-2 border-t border-zinc-800/90 px-5 py-3.5">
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
        )}

        {/* Appearance Tab */}
        {activeTab === "appearance" && (
          <div className="flex min-h-0 flex-1 flex-col">
            <div className="min-h-0 flex-1 space-y-5 overflow-y-auto px-5 py-4">
              {/* Live Preview Card */}
              <div className="rounded-xl border border-zinc-800 bg-zinc-900/60 p-3.5">
                <div className="flex items-center justify-between gap-2">
                  <div className="flex items-center gap-2">
                    <span className="rounded bg-sky-500/15 px-1.5 py-0.5 font-mono text-[10px] font-semibold text-sky-300 ring-1 ring-sky-500/30">
                      PREVIEW
                    </span>
                    <span className="text-xs font-semibold text-zinc-100">
                      实时字号与配色预览
                    </span>
                  </div>
                  <span className="font-mono text-[10px] text-zinc-500">
                    UI {appearance.fontSize}px · 代码 {appearance.codeFontSize}px
                  </span>
                </div>
                <p className="mt-1.5 text-[11px] leading-relaxed text-zinc-400">
                  所有看板卡片、工单对话、侧边栏与按钮均随界面字号等比缩放；支持随时按{" "}
                  <kbd className="rounded bg-zinc-800 px-1 py-0.5 font-mono text-[10px] text-zinc-300">
                    Ctrl + / - / 0
                  </kbd>{" "}
                  快捷调节。
                </p>
                <div className="mc-code-surface mc-dark-terminal mt-2.5 overflow-x-auto rounded-lg border border-zinc-800/80 bg-[#090a0d] px-3 py-2 font-mono text-zinc-200">
                  <span className="text-emerald-400">✓</span>{" "}
                  <span className="text-sky-300">megacook</span> build finished in{" "}
                  <span className="text-amber-300">1.42s</span> (0 warnings)
                </div>
              </div>

              {/* Global UI Font Size */}
              <section className="space-y-2.5">
                <div className="flex items-center justify-between">
                  <div className="flex items-center gap-1.5">
                    <Type className="h-3.5 w-3.5 text-sky-400" />
                    <span className="text-xs font-semibold text-zinc-200">
                      界面字体大小
                    </span>
                  </div>
                  <span className="rounded-md bg-zinc-900 px-2 py-0.5 font-mono text-[11px] text-sky-300 ring-1 ring-zinc-800">
                    {appearance.fontSize}px · {fontScalePercent}%
                  </span>
                </div>

                {/* Preset Pills */}
                <div className="grid grid-cols-5 gap-1.5">
                  {FONT_SIZE_PRESETS.map((preset) => {
                    const active = appearance.fontSize === preset.size;
                    return (
                      <button
                        key={preset.size}
                        type="button"
                        onClick={() => updateAppearance({ fontSize: preset.size })}
                        className={`flex flex-col items-center rounded-lg border px-2 py-1.5 transition ${
                          active
                            ? "border-sky-500/60 bg-sky-500/15 text-sky-200"
                            : "border-zinc-800 bg-zinc-900/60 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
                        }`}
                      >
                        <span className="text-[11px] font-medium">
                          {preset.label}
                        </span>
                        <span className="font-mono text-[10px] opacity-75">
                          {preset.size}px
                        </span>
                      </button>
                    );
                  })}
                </div>

                {/* Fine Slider + Stepper */}
                <div className="flex items-center gap-2.5 rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-3 py-2">
                  <button
                    type="button"
                    disabled={appearance.fontSize <= FONT_SIZE_MIN}
                    onClick={() =>
                      updateAppearance({ fontSize: appearance.fontSize - 1 })
                    }
                    className="rounded-md p-1 text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30"
                    title="缩小字号"
                  >
                    <Minus className="h-3.5 w-3.5" />
                  </button>
                  <input
                    type="range"
                    min={FONT_SIZE_MIN}
                    max={FONT_SIZE_MAX}
                    step={1}
                    value={appearance.fontSize}
                    onChange={(e) =>
                      updateAppearance({ fontSize: Number(e.target.value) })
                    }
                    className="h-1.5 flex-1 cursor-pointer accent-sky-400"
                    aria-label="界面字体大小"
                  />
                  <button
                    type="button"
                    disabled={appearance.fontSize >= FONT_SIZE_MAX}
                    onClick={() =>
                      updateAppearance({ fontSize: appearance.fontSize + 1 })
                    }
                    className="rounded-md p-1 text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30"
                    title="增大字号"
                  >
                    <Plus className="h-3.5 w-3.5" />
                  </button>
                </div>
              </section>

              {/* Code & Log Font Size */}
              <section className="space-y-2.5">
                <div className="flex items-center justify-between">
                  <div>
                    <span className="text-xs font-semibold text-zinc-200">
                      代码与日志字号
                    </span>
                    <p className="text-[11px] text-zinc-500">
                      独立控制终端输出、Agent 运行日志、代码块与 Diff 视图字号
                    </p>
                  </div>
                  <span className="rounded-md bg-zinc-900 px-2 py-0.5 font-mono text-[11px] text-zinc-300 ring-1 ring-zinc-800">
                    {appearance.codeFontSize}px
                  </span>
                </div>

                <div className="flex items-center gap-2">
                  <div className="flex flex-1 items-center gap-2 rounded-xl border border-zinc-800/80 bg-zinc-900/40 px-3 py-2">
                    <button
                      type="button"
                      disabled={appearance.codeFontSize <= CODE_FONT_SIZE_MIN}
                      onClick={() =>
                        updateAppearance({
                          codeFontSize: appearance.codeFontSize - 1,
                        })
                      }
                      className="rounded-md p-1 text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30"
                      title="缩小代码字号"
                    >
                      <Minus className="h-3.5 w-3.5" />
                    </button>
                    <input
                      type="range"
                      min={CODE_FONT_SIZE_MIN}
                      max={CODE_FONT_SIZE_MAX}
                      step={1}
                      value={appearance.codeFontSize}
                      onChange={(e) =>
                        updateAppearance({
                          codeFontSize: Number(e.target.value),
                        })
                      }
                      className="h-1.5 flex-1 cursor-pointer accent-sky-400"
                      aria-label="代码与日志字号"
                    />
                    <button
                      type="button"
                      disabled={appearance.codeFontSize >= CODE_FONT_SIZE_MAX}
                      onClick={() =>
                        updateAppearance({
                          codeFontSize: appearance.codeFontSize + 1,
                        })
                      }
                      className="rounded-md p-1 text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-30"
                      title="增大代码字号"
                    >
                      <Plus className="h-3.5 w-3.5" />
                    </button>
                  </div>

                  <div className="flex items-center gap-1">
                    {CODE_SIZE_PRESETS.map((sz) => (
                      <button
                        key={sz}
                        type="button"
                        onClick={() => updateAppearance({ codeFontSize: sz })}
                        className={`rounded-lg border px-2 py-1.5 font-mono text-[11px] transition ${
                          appearance.codeFontSize === sz
                            ? "border-sky-500/60 bg-sky-500/15 text-sky-300"
                            : "border-zinc-800 bg-zinc-900/60 text-zinc-400 hover:text-zinc-200"
                        }`}
                      >
                        {sz}
                      </button>
                    ))}
                  </div>
                </div>
              </section>

              {/* Surface Theme */}
              <section className="space-y-2">
                <span className="text-xs font-semibold text-zinc-200">
                  界面配色主题
                </span>
                <div className="grid grid-cols-2 gap-2">
                  {THEME_OPTIONS.map((t) => {
                    const active = appearance.theme === t.id;
                    return (
                      <button
                        key={t.id}
                        type="button"
                        onClick={() => updateAppearance({ theme: t.id })}
                        className={`flex items-center gap-3 rounded-xl border p-2.5 text-left transition ${
                          active
                            ? "border-sky-500/60 bg-sky-500/10"
                            : "border-zinc-800 bg-zinc-900/50 hover:border-zinc-700"
                        }`}
                      >
                        <div className="flex h-8 w-10 shrink-0 overflow-hidden rounded-lg border border-zinc-700/70">
                          <span
                            className="h-full flex-1"
                            style={{ backgroundColor: t.swatches[0] }}
                          />
                          <span
                            className="h-full flex-1"
                            style={{ backgroundColor: t.swatches[1] }}
                          />
                          <span
                            className="h-full w-2.5"
                            style={{ backgroundColor: t.swatches[2] }}
                          />
                        </div>
                        <div className="min-w-0 flex-1">
                          <div className="flex items-center justify-between gap-1">
                            <span className="text-xs font-medium text-zinc-100">
                              {t.label}
                            </span>
                            {active && (
                              <Check className="h-3.5 w-3.5 shrink-0 text-sky-400" />
                            )}
                          </div>
                          <p className="truncate text-[10.5px] text-zinc-500">
                            {t.description}
                          </p>
                        </div>
                      </button>
                    );
                  })}
                </div>
              </section>

              {/* Accent Color */}
              <section className="space-y-2">
                <span className="text-xs font-semibold text-zinc-200">
                  强调色
                </span>
                <div className="flex flex-wrap gap-2">
                  {ACCENT_OPTIONS.map((a) => {
                    const active = appearance.accent === a.id;
                    return (
                      <button
                        key={a.id}
                        type="button"
                        onClick={() => updateAppearance({ accent: a.id })}
                        className={`inline-flex items-center gap-2 rounded-lg border px-2.5 py-1.5 text-xs transition ${
                          active
                            ? "border-sky-500/60 bg-sky-500/15 font-medium text-zinc-100"
                            : "border-zinc-800 bg-zinc-900/50 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
                        }`}
                      >
                        <span
                          className="h-3 w-3 rounded-full ring-1 ring-white/20"
                          style={{ backgroundColor: a.swatch }}
                        />
                        {a.label}
                      </button>
                    );
                  })}
                </div>
              </section>

              {/* Font Family & Reduce Motion */}
              <section className="grid grid-cols-1 gap-3 sm:grid-cols-2">
                <div className="space-y-2">
                  <span className="text-xs font-semibold text-zinc-200">
                    界面字体
                  </span>
                  <div className="flex flex-col gap-1.5">
                    {FONT_FAMILY_OPTIONS.map((f) => {
                      const active = appearance.fontFamily === f.id;
                      return (
                        <button
                          key={f.id}
                          type="button"
                          onClick={() => updateAppearance({ fontFamily: f.id })}
                          className={`flex items-center justify-between rounded-lg border px-2.5 py-1.5 text-left transition ${
                            active
                              ? "border-sky-500/60 bg-sky-500/12 text-zinc-100"
                              : "border-zinc-800 bg-zinc-900/50 text-zinc-400 hover:border-zinc-700 hover:text-zinc-200"
                          }`}
                        >
                          <span className="text-xs font-medium">{f.label}</span>
                          <span className="font-mono text-[10px] text-zinc-500">
                            {f.preview}
                          </span>
                        </button>
                      );
                    })}
                  </div>
                </div>

                <div className="flex flex-col justify-between rounded-xl border border-zinc-800/80 bg-zinc-900/40 p-3">
                  <div className="space-y-1">
                    <div className="flex items-center gap-1.5 text-xs font-semibold text-zinc-200">
                      <Sparkles className="h-3.5 w-3.5 text-sky-400" />
                      动效与专注
                    </div>
                    <p className="text-[11px] leading-relaxed text-zinc-500">
                      减弱脉冲、流光文字和过渡动效，长时间盯屏更省心。
                    </p>
                  </div>
                  <button
                    type="button"
                    role="switch"
                    aria-checked={appearance.reduceMotion}
                    onClick={() =>
                      updateAppearance({
                        reduceMotion: !appearance.reduceMotion,
                      })
                    }
                    className="mt-3 flex items-center justify-between rounded-lg border border-zinc-800 bg-zinc-950/60 px-2.5 py-2 text-xs text-zinc-300 transition hover:border-zinc-700"
                  >
                    <span>减弱界面动效</span>
                    <span
                      className={`inline-flex h-4 w-7 items-center rounded-full p-0.5 transition-colors ${
                        appearance.reduceMotion ? "bg-sky-500" : "bg-zinc-700"
                      }`}
                    >
                      <span
                        className={`h-3 w-3 rounded-full bg-white transition-transform ${
                          appearance.reduceMotion
                            ? "translate-x-3"
                            : "translate-x-0"
                        }`}
                      />
                    </span>
                  </button>
                </div>
              </section>
            </div>

            <div className="flex shrink-0 items-center justify-between gap-2 border-t border-zinc-800/90 px-5 py-3.5">
              <button
                type="button"
                disabled={isDefaultAppearance}
                onClick={() => resetAppearance()}
                className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-400 ring-1 ring-zinc-800 transition hover:bg-zinc-800 hover:text-zinc-200 disabled:opacity-40"
              >
                <RotateCcw className="h-3.5 w-3.5" />
                恢复默认外观
              </button>
              <button
                type="button"
                onClick={onClose}
                className="rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
              >
                完成
              </button>
            </div>
          </div>
        )}
      </div>
    </div>
  );
}
