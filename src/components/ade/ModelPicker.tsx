import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import {
  Check,
  ChevronDown,
  Loader2,
  RefreshCw,
  Search,
  Sparkles,
} from "lucide-react";
import { adeApi } from "../../api/ade";
import type {
  AgentProvider,
  ModelOption,
  ProviderModelsResponse,
  SshTargetConfig,
} from "../../types";

const CURSOR_EFFORT_KEYS = new Set(["reasoning", "reasoning_effort", "effort"]);
const CURSOR_EFFORT_LEVELS = ["none", "minimal", "low", "medium", "high", "xhigh", "max"] as const;
const DEFAULT_BRACKET_EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;

interface CursorEffortOptions {
  options: Array<{ id: string; label: string }>;
  emptyReason: string;
}

function getBracketBase(modelId: string): string | null {
  const idx = modelId.indexOf("[");
  if (idx <= 0 || !modelId.endsWith("]")) return null;
  return modelId.slice(0, idx);
}

function resolveCursorEffortOptions(
  value: string,
  models: ModelOption[],
  loading: boolean,
): CursorEffortOptions {
  if (!value || value === "auto" || value.startsWith("auto-")) {
    return { options: [], emptyReason: "请先选择具体模型" };
  }

  // 1. ACP parameterized model IDs, e.g. `gpt-6.3-astra[context=272k,reasoning=high,fast=false]`
  const bracketMatch = /^([^[]+)\[([^\]]*)\]$/.exec(value);
  if (bracketMatch) {
    const [, base, rawParams] = bracketMatch;
    const parts = rawParams
      .split(",")
      .map((p) => p.trim())
      .filter(Boolean);
    const effortIdx = parts.findIndex((p) => {
      const eq = p.indexOf("=");
      return eq > 0 && CURSOR_EFFORT_KEYS.has(p.slice(0, eq).trim());
    });
    if (effortIdx === -1) {
      return { options: [], emptyReason: "该模型不支持切换推理强度" };
    }
    const [key, currentLevel] = parts[effortIdx].split("=").map((s) => s.trim());
    const levels: string[] = [...DEFAULT_BRACKET_EFFORT_LEVELS];
    if (currentLevel && !levels.includes(currentLevel)) {
      const orderIdx = CURSOR_EFFORT_LEVELS.indexOf(
        currentLevel as (typeof CURSOR_EFFORT_LEVELS)[number],
      );
      if (orderIdx !== -1 && orderIdx < 2) {
        levels.unshift(currentLevel);
      } else {
        levels.push(currentLevel);
      }
    }
    return {
      options: levels.map((level) => {
        const nextParts = [...parts];
        nextParts[effortIdx] = `${key}=${level}`;
        return { id: `${base}[${nextParts.join(",")}]`, label: level };
      }),
      emptyReason: "",
    };
  }

  // 2. CLI flat suffix model IDs, e.g. `gpt-6.3-astra-high` / `gpt-6.3-astra-high-fast`
  const fast = value.endsWith("-fast") ? "-fast" : "";
  const base = value
    .replace(/-fast$/, "")
    .replace(/-(none|minimal|low|medium|high|xhigh|max)$/, "");
  const ids = new Set(models.map((m) => m.id));
  const options: Array<{ id: string; label: string }> = [];
  for (const level of ["", ...CURSOR_EFFORT_LEVELS]) {
    const id = base + (level ? `-${level}` : "") + fast;
    if (ids.has(id)) {
      options.push({ id, label: level || "模型默认" });
    }
  }
  if (options.length < 2 || !options.some((o) => o.id === value)) {
    return {
      options: [],
      emptyReason: loading ? "正在读取模型列表…" : "该模型不支持切换推理强度",
    };
  }
  return { options, emptyReason: "" };
}

interface ModelPickerProps {
  provider: AgentProvider;
  customCommand?: string;
  ssh?: SshTargetConfig | null;
  value: string;
  onChange: (modelId: string) => void;
  onCatalogChange?: (catalog: ProviderModelsResponse | null) => void;
}

const SOURCE_BADGE: Record<
  ProviderModelsResponse["source"],
  { label: string; className: string }
> = {
  acp: {
    label: "ACP 实时",
    className: "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30",
  },
  codex_app_server: {
    label: "AppServer 实时",
    className: "bg-emerald-500/15 text-emerald-300 ring-1 ring-emerald-500/30",
  },
  catalog_json: {
    label: "本地目录",
    className: "bg-violet-500/15 text-violet-300 ring-1 ring-violet-500/30",
  },
  cli: {
    label: "CLI 读取",
    className: "bg-sky-500/15 text-sky-300 ring-1 ring-sky-500/30",
  },
  preset: {
    label: "预设列表",
    className: "bg-zinc-800 text-zinc-300 ring-1 ring-zinc-700",
  },
  none: {
    label: "手动输入",
    className: "bg-zinc-900 text-zinc-500 ring-1 ring-zinc-800",
  },
};

export function ModelPicker({
  provider,
  customCommand = "",
  ssh = null,
  value,
  onChange,
  onCatalogChange,
}: ModelPickerProps) {
  const [open, setOpen] = useState(false);
  const [loading, setLoading] = useState(false);
  const [search, setSearch] = useState("");
  const [catalog, setCatalog] = useState<ProviderModelsResponse | null>(null);
  const rootRef = useRef<HTMLDivElement | null>(null);

  useEffect(() => {
    onCatalogChange?.(catalog);
  }, [catalog, onCatalogChange]);

  const sshEnabled = Boolean(ssh?.enabled);
  const sshHost = ssh?.host?.trim() ?? "";
  const sshUser = ssh?.user?.trim() ?? "";
  const sshPort = ssh?.port ?? null;
  const sshIdentity = ssh?.identityFile?.trim() ?? "";
  const sshCwd = ssh?.remoteCwd?.trim() ?? "";

  const loadModels = useCallback(
    async (forceRefresh = false) => {
      if (sshEnabled && !sshHost) {
        setCatalog({
          provider,
          models: [],
          currentModelId: null,
          source: "none",
          acpSupported: false,
          note: "填写 SSH 主机名后可自动探测远程模型，或直接手动输入模型 ID",
        });
        return;
      }
      setLoading(true);
      try {
        const res = await adeApi.listProviderModels({
          provider,
          customCommand,
          ssh: sshEnabled
            ? {
                enabled: true,
                host: sshHost,
                user: sshUser,
                port: sshPort,
                identityFile: sshIdentity,
                remoteCwd: sshCwd,
              }
            : null,
          forceRefresh,
        });
        setCatalog(res);
      } catch {
        setCatalog({
          provider,
          models: [],
          currentModelId: null,
          source: "none",
          acpSupported: false,
          note: "读取模型列表失败，可直接手动输入模型 ID",
        });
      } finally {
        setLoading(false);
      }
    },
    [
      provider,
      customCommand,
      sshEnabled,
      sshHost,
      sshUser,
      sshPort,
      sshIdentity,
      sshCwd,
    ],
  );

  useEffect(() => {
    const delay = sshEnabled ? 450 : 0;
    const tid = window.setTimeout(() => {
      void loadModels(false);
    }, delay);
    return () => window.clearTimeout(tid);
  }, [loadModels, sshEnabled]);

  useEffect(() => {
    if (!open) return;
    const onMouseDown = (e: MouseEvent) => {
      if (rootRef.current && !rootRef.current.contains(e.target as Node)) {
        setOpen(false);
      }
    };
    window.addEventListener("mousedown", onMouseDown);
    return () => window.removeEventListener("mousedown", onMouseDown);
  }, [open]);

  const models = catalog?.models ?? [];
  const cursorEffort = useMemo(
    () =>
      provider === "cursor"
        ? resolveCursorEffortOptions(value, models, loading)
        : { options: [], emptyReason: "" },
    [provider, value, models, loading],
  );

  const filtered = useMemo(() => {
    const q = search.trim().toLowerCase();
    if (!q) return models;
    return models.filter(
      (m) =>
        m.id.toLowerCase().includes(q) ||
        m.name.toLowerCase().includes(q) ||
        (m.description?.toLowerCase().includes(q) ?? false),
    );
  }, [models, search]);

  const valueBracketBase = useMemo(() => getBracketBase(value), [value]);

  const selectedModel = useMemo(() => {
    const exact = models.find((m) => m.id === value);
    if (exact) return exact;
    if (valueBracketBase) {
      return models.find((m) => getBracketBase(m.id) === valueBracketBase) ?? null;
    }
    return null;
  }, [models, value, valueBracketBase]);

  const badge = catalog ? SOURCE_BADGE[catalog.source] : null;
  const trimmedSearch = search.trim();
  const canUseCustomSearch =
    trimmedSearch.length > 0 &&
    !models.some((m) => m.id.toLowerCase() === trimmedSearch.toLowerCase());

  return (
    <div ref={rootRef} className="relative space-y-1">
      <div className="flex items-center justify-between gap-2">
        <span className="text-xs text-zinc-300">模型选择</span>
        <div className="flex items-center gap-1.5">
          {badge && (
            <span
              className={`inline-flex items-center gap-1 rounded px-1.5 py-0.5 text-[10px] font-medium ${badge.className}`}
              title={catalog?.note ?? undefined}
            >
              {catalog?.source === "acp" && <Sparkles className="h-2.5 w-2.5" />}
              {badge.label}
            </span>
          )}
          <button
            type="button"
            disabled={loading}
            onClick={() => void loadModels(true)}
            title="通过 ACP / 本地目录重新探测可用模型"
            className="flex h-5 w-5 items-center justify-center rounded text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-100 disabled:opacity-40"
          >
            <RefreshCw className={`h-3 w-3 ${loading ? "animate-spin" : ""}`} />
          </button>
        </div>
      </div>

      {/* Trigger */}
      <button
        type="button"
        onClick={() => setOpen((v) => !v)}
        className="flex w-full items-center justify-between gap-2 rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-left text-xs text-zinc-100 outline-none transition hover:border-zinc-700 focus:border-sky-500"
      >
        <span className="min-w-0 truncate">
          {loading && !catalog ? (
            <span className="inline-flex items-center gap-1.5 text-zinc-400">
              <Loader2 className="h-3 w-3 animate-spin" />
              正在通过 ACP 读取模型...
            </span>
          ) : value ? (
            <span className="flex items-center gap-1.5 truncate">
              <span className="truncate font-medium">
                {selectedModel?.name ?? value}
              </span>
              {selectedModel && selectedModel.name !== value && (
                <span className="truncate font-mono text-[10px] text-zinc-500">
                  {value}
                </span>
              )}
            </span>
          ) : (
            <span className="text-zinc-400">
              CLI 默认模型
              {catalog?.currentModelId ? ` (${catalog.currentModelId})` : ""}
            </span>
          )}
        </span>
        <ChevronDown
          className={`h-3.5 w-3.5 shrink-0 text-zinc-500 transition-transform ${
            open ? "rotate-180" : ""
          }`}
        />
      </button>

      {catalog?.note && (
        <p className="truncate text-[10px] text-zinc-500" title={catalog.note}>
          {catalog.note}
        </p>
      )}

      {/* Searchable Dropdown */}
      {open && (
        <div className="absolute right-0 left-0 z-50 mt-1 overflow-hidden rounded-xl border border-zinc-800 bg-zinc-950 shadow-2xl">
          <div className="flex items-center gap-1.5 border-b border-zinc-800/80 px-2.5 py-2">
            <Search className="h-3.5 w-3.5 shrink-0 text-zinc-500" />
            <input
              type="text"
              autoFocus
              value={search}
              onChange={(e) => setSearch(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter" && canUseCustomSearch) {
                  e.preventDefault();
                  onChange(trimmedSearch);
                  setSearch("");
                  setOpen(false);
                }
              }}
              placeholder="搜索或直接输入自定义模型 ID..."
              className="w-full bg-transparent text-xs text-zinc-200 placeholder-zinc-500 outline-none"
            />
          </div>

          <div className="max-h-60 overflow-y-auto p-1">
            {/* Always-first "CLI Default" row */}
            <button
              type="button"
              onClick={() => {
                onChange("");
                setOpen(false);
              }}
              className={`flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition ${
                value === ""
                  ? "bg-sky-500/15 text-sky-200"
                  : "text-zinc-300 hover:bg-zinc-900"
              }`}
            >
              <div className="min-w-0">
                <div className="font-medium">使用 CLI 默认模型</div>
                {catalog?.currentModelId && (
                  <div className="truncate font-mono text-[10px] text-zinc-500">
                    当前默认: {catalog.currentModelId}
                  </div>
                )}
              </div>
              {value === "" && <Check className="h-3.5 w-3.5 shrink-0 text-sky-400" />}
            </button>

            {filtered.map((m) => {
              const active =
                value === m.id ||
                (valueBracketBase !== null && getBracketBase(m.id) === valueBracketBase);
              return (
                <button
                  key={m.id}
                  type="button"
                  onClick={() => {
                    onChange(m.id);
                    setOpen(false);
                  }}
                  className={`flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition ${
                    active
                      ? "bg-sky-500/15 text-sky-200"
                      : "text-zinc-200 hover:bg-zinc-900"
                  }`}
                >
                  <div className="min-w-0 flex-1">
                    <div className="flex items-center gap-1.5">
                      <span className="truncate font-medium">{m.name}</span>
                      {m.isDefault && (
                        <span className="shrink-0 rounded bg-zinc-800 px-1 py-0.5 text-[9px] text-zinc-400">
                          默认
                        </span>
                      )}
                    </div>
                    <div className="truncate font-mono text-[10px] text-zinc-500">
                      {m.id}
                      {m.description ? ` · ${m.description}` : ""}
                    </div>
                  </div>
                  {active && (
                    <Check className="h-3.5 w-3.5 shrink-0 text-sky-400" />
                  )}
                </button>
              );
            })}

            {canUseCustomSearch && (
              <button
                type="button"
                onClick={() => {
                  onChange(trimmedSearch);
                  setSearch("");
                  setOpen(false);
                }}
                className="mt-1 flex w-full items-center justify-between gap-2 rounded-lg border border-dashed border-zinc-800 px-2.5 py-1.5 text-left text-xs text-sky-300 hover:bg-zinc-900"
              >
                <span className="truncate">
                  使用自定义模型 ID: <code className="font-mono">{trimmedSearch}</code>
                </span>
              </button>
            )}

            {filtered.length === 0 && !canUseCustomSearch && (
              <div className="px-2.5 py-4 text-center text-[11px] text-zinc-500">
                {loading ? "正在读取模型列表..." : "没有匹配的模型，可直接输入 ID 回车"}
              </div>
            )}
          </div>
        </div>
      )}
      {provider === "cursor" && (
        <label className="mt-2 block space-y-1">
          <span className="text-xs text-zinc-300">推理强度（Effort）</span>
          <select
            className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 disabled:opacity-50"
            disabled={cursorEffort.options.length < 2}
            value={cursorEffort.options.length >= 2 ? value : ""}
            onChange={(e) => onChange(e.target.value)}
          >
            {cursorEffort.options.length < 2 ? (
              <option value="">{cursorEffort.emptyReason}</option>
            ) : (
              cursorEffort.options.map((opt) => (
                <option key={opt.id} value={opt.id}>
                  {opt.label}
                </option>
              ))
            )}
          </select>
        </label>
      )}
    </div>
  );
}
