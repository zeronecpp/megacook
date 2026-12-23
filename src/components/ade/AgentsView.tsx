import { useEffect, useMemo, useState } from "react";
import {
  ArrowUpCircle,
  Bot,
  Check,
  CheckCircle2,
  Cloud,
  Cpu,
  Download,
  Edit3,
  GitMerge,
  Laptop,
  Loader2,
  PlugZap,
  Plus,
  RefreshCw,
  Server,
  Trash2,
  X,
  XCircle,
} from "lucide-react";
import { adeApi } from "../../api/ade";
import type {
  AdeSnapshot,
  AgentProfile,
  AgentProvider,
  CodexCloudConfig,
  CodexCloudEnvironment,
  IssueStatus,
  ModelOption,
  ProviderModelsResponse,
  RemoteUpdateResult,
  RuntimeUpdateInfo,
  SaveAgentRequest,
  SshConfigHost,
  SshTargetConfig,
  SshTestResult,
} from "../../types";
import {
  AVATAR_COLOR_MAP,
  BUILT_IN_STATUS_ORDER,
  PROVIDER_META,
  STATUS_META,
  formatDurationMs,
  formatRelativeTime,
} from "./config";
import { AgentAvatar, StatusIcon } from "./Glyphs";
import { ModelPicker } from "./ModelPicker";

const DEFAULT_CODEX_EFFORT_LEVELS = ["low", "medium", "high", "xhigh", "max"] as const;
const DEFAULT_CLAUDE_EFFORT_LEVELS = ["low", "medium", "high", "max"] as const;

function effortSettings(
  provider: AgentProvider,
  args = "",
  modelMeta?: ModelOption | null,
) {
  const codex = provider === "codex";
  const claude = provider === "claude";
  if (!codex && !claude) {
    return {
      levels: [] as string[],
      value: "",
      defaultEffort: null as string | null,
      apply: (_level: string) => args,
    };
  }

  const pattern = codex
    ? /(?:^|\s)(?:-c|--config)\s+model_reasoning_effort=(?:"([^"]+)"|'([^']+)'|(\S+))/
    : /(?:^|\s)--effort(?:=|\s+)(?:"([^"]+)"|'([^']+)'|(\S+))/;
  const match = pattern.exec(args);
  const value = (match?.[1] ?? match?.[2] ?? match?.[3] ?? "").trim();
  const base = match
    ? `${args.slice(0, match.index)} ${args.slice(match.index + match[0].length)}`
        .replace(/\s+/g, " ")
        .trim()
    : args.trim();

  const advertised = codex
    ? (modelMeta?.supportedReasoningEfforts ?? []).filter(Boolean)
    : [];
  const levels =
    advertised.length > 0
      ? [...advertised]
      : codex
        ? [...DEFAULT_CODEX_EFFORT_LEVELS]
        : [...DEFAULT_CLAUDE_EFFORT_LEVELS];
  if (value && !levels.includes(value)) {
    levels.push(value);
  }

  const flag = codex ? "-c model_reasoning_effort=" : "--effort ";
  return {
    levels,
    value,
    defaultEffort: codex ? (modelMeta?.defaultReasoningEffort ?? null) : null,
    apply: (level: string) =>
      level ? `${base} ${flag}${level}`.trim() : base,
  };
}

interface AgentsViewProps {
  ade: AdeSnapshot;
  refreshing: boolean;
  onRefresh: () => void;
  onSaveAgent: (req: SaveAgentRequest) => Promise<void>;
  onDeleteAgent: (agentId: string) => Promise<void>;
  onSetHandoffs: (
    handoffs: Partial<Record<IssueStatus, string>>,
  ) => Promise<void>;
  onOpenIssue: (issueId: string) => void;
}

const PROVIDERS: AgentProvider[] = [
  "cursor",
  "codex",
  "antigravity",
  "gemini",
  "codebuddy",
  "claude",
  "opencode",
  "custom",
];

const AVATAR_COLORS = Object.keys(AVATAR_COLOR_MAP);

function emptySshConfig(enabled = false): SshTargetConfig {
  return {
    enabled,
    host: "",
    user: "",
    port: null,
    identityFile: "",
    remoteCwd: "",
  };
}

function emptyCodexCloudConfig(enabled = false): CodexCloudConfig {
  return {
    enabled,
    envId: "",
    label: "",
  };
}

interface SavedCloudEnv {
  key: string;
  cloud: CodexCloudConfig;
  displayLabel: string;
  repositories: string[];
  isDefault: boolean;
  discovered: boolean;
  agentNames: string[];
}

function codexCloudEnvKey(cloud: CodexCloudConfig): string {
  const id = cloud.envId.trim();
  if (!id || id === "asenvcfg_base") return "__default__";
  return id;
}

function formatCodexCloudLabel(cloud: CodexCloudConfig): string {
  const label = cloud.label.trim();
  const envId = cloud.envId.trim();
  if (label) return label;
  if (envId && envId !== "asenvcfg_base") {
    return envId.length > 26 ? `…${envId.slice(-18)}` : envId;
  }
  return "默认云环境";
}

interface SavedRemoteMachine {
  key: string;
  ssh: SshTargetConfig;
  displayHost: string;
  agentNames: string[];
}

function sshMachineKey(ssh: SshTargetConfig): string {
  return [
    ssh.host.trim(),
    ssh.user.trim(),
    ssh.port ?? "",
    ssh.identityFile.trim(),
    ssh.remoteCwd.trim(),
  ].join("|");
}

function formatSshDisplayHost(ssh: SshTargetConfig): string {
  const host = ssh.host.trim();
  const user = ssh.user.trim();
  const userPrefix = user && !host.includes("@") ? `${user}@` : "";
  const portSuffix = ssh.port ? `:${ssh.port}` : "";
  return `${userPrefix}${host}${portSuffix}`;
}

export function AgentsView({
  ade,
  refreshing,
  onRefresh,
  onSaveAgent,
  onDeleteAgent,
  onSetHandoffs,
  onOpenIssue,
}: AgentsViewProps) {
  const [editing, setEditing] = useState<SaveAgentRequest | null>(null);
  const [saving, setSaving] = useState(false);
  const [activeModelCatalog, setActiveModelCatalog] =
    useState<ProviderModelsResponse | null>(null);
  const [sshConfigHosts, setSshConfigHosts] = useState<SshConfigHost[]>([]);
  const [discoveredCloudEnvs, setDiscoveredCloudEnvs] = useState<
    CodexCloudEnvironment[]
  >([]);
  const [loadingCloudEnvs, setLoadingCloudEnvs] = useState(false);
  const [showManualSshForm, setShowManualSshForm] = useState(false);
  const [showManualCloudForm, setShowManualCloudForm] = useState(false);
  const [testingSsh, setTestingSsh] = useState(false);
  const [sshTestResult, setSshTestResult] = useState<SshTestResult | null>(null);
  const [togglingAutoUpdate, setTogglingAutoUpdate] = useState(false);
  const [togglingAutoResume, setTogglingAutoResume] = useState(false);
  const [remoteUpdatingIds, setRemoteUpdatingIds] = useState<Record<string, boolean>>({});
  const [remoteUpdateFeedback, setRemoteUpdateFeedback] = useState<
    Record<string, RemoteUpdateResult>
  >({});

  const runtimeUpdateMap = useMemo(
    () => new Map(ade.runtimeUpdates.map((u) => [u.provider, u])),
    [ade.runtimeUpdates],
  );

  const anyRuntimeBusy = useMemo(
    () =>
      ade.runtimeUpdates.some(
        (u) => u.state === "checking" || u.state === "updating",
      ),
    [ade.runtimeUpdates],
  );

  const handleCheckAllRuntimes = async (autoUpdate: boolean) => {
    await adeApi.checkAndUpdateRuntimes({
      autoUpdate,
      forceUpdate: autoUpdate,
    });
  };

  const handleUpdateSingleRuntime = async (provider: AgentProvider) => {
    await adeApi.checkAndUpdateRuntimes({
      autoUpdate: true,
      forceUpdate: true,
      providers: [provider],
    });
  };

  const handleToggleAutoUpdate = async (enabled: boolean) => {
    setTogglingAutoUpdate(true);
    try {
      await adeApi.setAutoUpdateRuntimes(enabled);
    } finally {
      setTogglingAutoUpdate(false);
    }
  };

  const handleToggleAutoResume = async (enabled: boolean) => {
    setTogglingAutoResume(true);
    try {
      await adeApi.setAutoResumeOnQuota(enabled);
    } finally {
      setTogglingAutoResume(false);
    }
  };

  const handleUpdateRemoteAgent = async (agent: AgentProfile) => {
    if (!agent.ssh?.enabled) return;
    setRemoteUpdatingIds((prev) => ({ ...prev, [agent.id]: true }));
    try {
      const res = await adeApi.updateRemoteRuntime({
        provider: agent.provider,
        customCommand: agent.customCommand,
        ssh: agent.ssh,
      });
      setRemoteUpdateFeedback((prev) => ({ ...prev, [agent.id]: res }));
    } catch (err) {
      setRemoteUpdateFeedback((prev) => ({
        ...prev,
        [agent.id]: {
          ok: false,
          beforeVersion: null,
          afterVersion: null,
          message: err instanceof Error ? err.message : String(err),
        },
      }));
    } finally {
      setRemoteUpdatingIds((prev) => ({ ...prev, [agent.id]: false }));
    }
  };

  const refreshCodexCloudEnvs = async () => {
    setLoadingCloudEnvs(true);
    try {
      const envs = await adeApi.listCodexCloudEnvironments();
      setDiscoveredCloudEnvs(envs);
    } finally {
      setLoadingCloudEnvs(false);
    }
  };

  useEffect(() => {
    if (!editing) return;
    setSshTestResult(null);
    let cancelled = false;
    void adeApi.listSshConfigHosts().then((hosts) => {
      if (!cancelled) setSshConfigHosts(hosts);
    });
    setLoadingCloudEnvs(true);
    void adeApi
      .listCodexCloudEnvironments()
      .then((envs) => {
        if (!cancelled) setDiscoveredCloudEnvs(envs);
      })
      .finally(() => {
        if (!cancelled) setLoadingCloudEnvs(false);
      });
    return () => {
      cancelled = true;
    };
  }, [editing?.id, Boolean(editing)]);

  const runtimeMap = useMemo(
    () => new Map(ade.runtimes.map((r) => [r.provider, r])),
    [ade.runtimes],
  );

  const activeRunByAgent = useMemo(() => {
    const map = new Map<string, (typeof ade.runs)[number]>();
    for (const r of ade.runs) {
      if (r.status === "running") {
        map.set(r.agentId, r);
      }
    }
    return map;
  }, [ade.runs]);

  const savedRemoteMachines = useMemo<SavedRemoteMachine[]>(() => {
    const map = new Map<string, SavedRemoteMachine>();
    for (const a of ade.agents) {
      if (!a.ssh?.enabled || !a.ssh.host.trim()) continue;
      const normalized: SshTargetConfig = {
        enabled: true,
        host: a.ssh.host.trim(),
        user: a.ssh.user.trim(),
        port: a.ssh.port ?? null,
        identityFile: a.ssh.identityFile.trim(),
        remoteCwd: a.ssh.remoteCwd.trim(),
      };
      const key = sshMachineKey(normalized);
      const existing = map.get(key);
      if (existing) {
        existing.agentNames.push(a.name);
      } else {
        map.set(key, {
          key,
          ssh: normalized,
          displayHost: formatSshDisplayHost(normalized),
          agentNames: [a.name],
        });
      }
    }
    return Array.from(map.values());
  }, [ade.agents]);

  const selectedRemoteMachineKey = useMemo(() => {
    if (!editing?.ssh?.enabled || !editing.ssh.host.trim()) return null;
    const key = sshMachineKey(editing.ssh);
    return savedRemoteMachines.some((m) => m.key === key) ? key : null;
  }, [editing?.ssh, savedRemoteMachines]);

  const savedCloudEnvs = useMemo<SavedCloudEnv[]>(() => {
    const map = new Map<string, SavedCloudEnv>();
    const byName = new Map<string, string>();
    // 1. Auto-discovered Codex Cloud environments from official Codex App cache (sorted owned-first)
    for (const env of discoveredCloudEnvs) {
      const normalized: CodexCloudConfig = {
        enabled: true,
        envId: env.isDefault ? "" : env.id,
        label: env.name,
      };
      const key = codexCloudEnvKey(normalized);
      byName.set(env.name.toLowerCase(), key);
      map.set(key, {
        key,
        cloud: normalized,
        displayLabel: env.name,
        repositories: env.repositories,
        isDefault: env.isDefault,
        discovered: true,
        agentNames: [],
      });
    }
    // 2. Merge existing agents' configured Cloud environments (also matching legacy name-in-envId)
    for (const a of ade.agents) {
      if (a.provider !== "codex" || !a.codexCloud?.enabled || a.ssh?.enabled) {
        continue;
      }
      const rawEnvId = a.codexCloud.envId.trim();
      const rawLabel = a.codexCloud.label.trim();
      const matchedKey =
        byName.get(rawEnvId.toLowerCase()) ??
        codexCloudEnvKey({ enabled: true, envId: rawEnvId, label: rawLabel });
      const existing = map.get(matchedKey);
      if (existing) {
        existing.agentNames.push(a.name);
        if (!existing.cloud.label && rawLabel) {
          existing.cloud.label = rawLabel;
          existing.displayLabel = formatCodexCloudLabel(existing.cloud);
        }
      } else {
        const normalized: CodexCloudConfig = {
          enabled: true,
          envId: rawEnvId,
          label: rawLabel,
        };
        map.set(matchedKey, {
          key: matchedKey,
          cloud: normalized,
          displayLabel: formatCodexCloudLabel(normalized),
          repositories: [],
          isDefault: matchedKey === "__default__",
          discovered: false,
          agentNames: [a.name],
        });
      }
    }
    return Array.from(map.values());
  }, [ade.agents, discoveredCloudEnvs]);

  const selectedCloudEnvKey = useMemo(() => {
    if (
      !editing ||
      editing.provider !== "codex" ||
      editing.ssh?.enabled ||
      !editing.codexCloud?.enabled
    ) {
      return null;
    }
    const rawId = editing.codexCloud.envId.trim();
    const directKey = codexCloudEnvKey(editing.codexCloud);
    if (savedCloudEnvs.some((e) => e.key === directKey)) return directKey;
    const byName = savedCloudEnvs.find(
      (e) => rawId && e.displayLabel.toLowerCase() === rawId.toLowerCase(),
    );
    return byName?.key ?? null;
  }, [editing, savedCloudEnvs]);

  const openNewAgent = () => {
    const firstOnline =
      ade.runtimes.find((r) => r.available)?.provider ?? "cursor";
    setShowManualSshForm(savedRemoteMachines.length === 0);
    setShowManualCloudForm(false);
    setEditing({
      id: null,
      name: "",
      role: "研发 Agent",
      provider: firstOnline,
      avatarColor: "sky",
      instructions: "",
      model: "",
      customCommand: "",
      extraArgs: "",
      autoMoveToReview: true,
      ssh: emptySshConfig(false),
      codexCloud: emptyCodexCloudConfig(false),
    });
  };

  const openEditAgent = (a: AgentProfile) => {
    const ssh = a.ssh ? { ...a.ssh } : emptySshConfig(false);
    const codexCloud = a.codexCloud
      ? { ...a.codexCloud }
      : emptyCodexCloudConfig(false);
    const matchesSaved =
      ssh.enabled &&
      Boolean(ssh.host.trim()) &&
      savedRemoteMachines.some((m) => m.key === sshMachineKey(ssh));
    setShowManualSshForm(!matchesSaved);
    setShowManualCloudForm(false);
    setEditing({
      id: a.id,
      name: a.name,
      role: a.role,
      provider: a.provider,
      avatarColor: a.avatarColor,
      instructions: a.instructions,
      model: a.model,
      customCommand: a.customCommand,
      extraArgs: a.extraArgs,
      autoMoveToReview: a.autoMoveToReview,
      ssh,
      codexCloud,
    });
  };

  const updateEditingSsh = (patch: Partial<SshTargetConfig>) => {
    setSshTestResult(null);
    setEditing((prev) => {
      if (!prev) return prev;
      const base = prev.ssh ?? emptySshConfig(false);
      const nextSsh = { ...base, ...patch };
      return {
        ...prev,
        ssh: nextSsh,
        codexCloud: nextSsh.enabled
          ? { ...(prev.codexCloud ?? emptyCodexCloudConfig(false)), enabled: false }
          : prev.codexCloud,
      };
    });
  };

  const handleSelectLocalMode = () => {
    setSshTestResult(null);
    setEditing((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        ssh: { ...(prev.ssh ?? emptySshConfig(false)), enabled: false },
        codexCloud: {
          ...(prev.codexCloud ?? emptyCodexCloudConfig(false)),
          enabled: false,
        },
      };
    });
  };

  const handleEnableCodexCloudMode = () => {
    setSshTestResult(null);
    setEditing((prev) => {
      if (!prev) return prev;
      const switchingProvider = prev.provider !== "codex";
      const curCloud = prev.codexCloud ?? emptyCodexCloudConfig(false);
      let nextCloud: CodexCloudConfig = { ...curCloud, enabled: true };
      if (
        !curCloud.envId.trim() &&
        !curCloud.label.trim() &&
        savedCloudEnvs.length > 0
      ) {
        setShowManualCloudForm(false);
        nextCloud = { ...savedCloudEnvs[0].cloud, enabled: true };
      } else if (savedCloudEnvs.length === 0) {
        setShowManualCloudForm(true);
      }
      // Strip local `-c model_reasoning_effort=...` because `codex exec --cloud` rejects local config overrides.
      const cleanedArgs = effortSettings("codex", effortSettings(prev.provider, prev.extraArgs).apply("")).apply("");
      return {
        ...prev,
        provider: "codex",
        model: switchingProvider ? "" : prev.model,
        extraArgs: cleanedArgs,
        ssh: { ...(prev.ssh ?? emptySshConfig(false)), enabled: false },
        codexCloud: nextCloud,
      };
    });
  };

  const updateEditingCloud = (patch: Partial<CodexCloudConfig>) => {
    setEditing((prev) => {
      if (!prev) return prev;
      const base = prev.codexCloud ?? emptyCodexCloudConfig(true);
      return {
        ...prev,
        codexCloud: { ...base, ...patch },
      };
    });
  };

  const handleSelectSavedCloudEnv = (env: SavedCloudEnv) => {
    setShowManualCloudForm(false);
    setEditing((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        provider: "codex",
        ssh: { ...(prev.ssh ?? emptySshConfig(false)), enabled: false },
        codexCloud: { ...env.cloud, enabled: true },
      };
    });
  };

  const handleStartCustomCloudEnv = () => {
    setShowManualCloudForm(true);
    setEditing((prev) => {
      if (!prev) return prev;
      return {
        ...prev,
        provider: "codex",
        ssh: { ...(prev.ssh ?? emptySshConfig(false)), enabled: false },
        codexCloud: emptyCodexCloudConfig(true),
      };
    });
  };

  const handleEnableSshMode = () => {
    setSshTestResult(null);
    setEditing((prev) => {
      if (!prev) return prev;
      const cur = prev.ssh ?? emptySshConfig(false);
      const disabledCloud = {
        ...(prev.codexCloud ?? emptyCodexCloudConfig(false)),
        enabled: false,
      };
      if (!cur.host.trim() && savedRemoteMachines.length > 0) {
        setShowManualSshForm(false);
        return {
          ...prev,
          ssh: { ...savedRemoteMachines[0].ssh, enabled: true },
          codexCloud: disabledCloud,
        };
      }
      if (savedRemoteMachines.length === 0) {
        setShowManualSshForm(true);
      }
      return {
        ...prev,
        ssh: { ...cur, enabled: true },
        codexCloud: disabledCloud,
      };
    });
  };

  const handleSelectSavedMachine = (machine: SavedRemoteMachine) => {
    setSshTestResult(null);
    setShowManualSshForm(false);
    setEditing((prev) => {
      if (!prev) return prev;
      return { ...prev, ssh: { ...machine.ssh, enabled: true } };
    });
  };

  const handleStartCustomRemoteMachine = () => {
    setSshTestResult(null);
    setShowManualSshForm(true);
    setEditing((prev) => {
      if (!prev) return prev;
      return { ...prev, ssh: emptySshConfig(true) };
    });
  };

  const handleApplySshConfigHost = (alias: string) => {
    const found = sshConfigHosts.find((h) => h.alias === alias);
    if (!found) return;
    // Use the alias directly so ~/.ssh/config ProxyJump / keys / options continue to work automatically
    updateEditingSsh({
      enabled: true,
      host: found.alias,
      user: "",
      port: null,
      identityFile: "",
    });
  };

  const handleTestSsh = async () => {
    if (!editing?.ssh?.enabled) return;
    setTestingSsh(true);
    setSshTestResult(null);
    try {
      const res = await adeApi.testSshAgent({
        provider: editing.provider,
        customCommand: editing.customCommand ?? "",
        ssh: editing.ssh,
      });
      setSshTestResult(res);
    } catch (err) {
      setSshTestResult({
        ok: false,
        latencyMs: 0,
        remoteInfo: "",
        remoteCliPath: null,
        remoteCwdExists: false,
        remoteHasGit: false,
        message: err instanceof Error ? err.message : String(err),
      });
    } finally {
      setTestingSsh(false);
    }
  };

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    if (!editing || !editing.name.trim()) return;
    if (editing.ssh?.enabled && !editing.ssh.host.trim()) return;
    setSaving(true);
    try {
      await onSaveAgent(editing);
      setEditing(null);
    } finally {
      setSaving(false);
    }
  };

  const handleHandoffChange = (status: IssueStatus, agentId: string) => {
    const next: Partial<Record<IssueStatus, string>> = { ...ade.handoffs };
    if (!agentId) {
      delete next[status];
    } else {
      next[status] = agentId;
    }
    void onSetHandoffs(next);
  };

  return (
    <div className="min-h-0 flex-1 overflow-y-auto p-5">
      <div className="mx-auto max-w-6xl space-y-6">
        {/* Page Header */}
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div>
            <h2 className="text-base font-semibold text-zinc-100">
              Agent 团队与本地运行时
            </h2>
            <p className="mt-0.5 text-xs text-zinc-400">
              将本地、SSH 或云端编程 Agent CLI 接入统一看板，作为团队成员分配 Issue、配置工作流自动交接
            </p>
          </div>
          <div className="flex items-center gap-2">
            <button
              type="button"
              onClick={onRefresh}
              disabled={refreshing}
              className="flex items-center gap-1.5 rounded-lg bg-zinc-900 px-3 py-1.5 text-xs font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800"
            >
              <RefreshCw
                className={`h-3.5 w-3.5 ${refreshing ? "animate-spin" : ""}`}
              />
              重新探测本地 CLI
            </button>
            <button
              type="button"
              onClick={openNewAgent}
              className="flex items-center gap-1.5 rounded-lg bg-sky-500 px-3.5 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400"
            >
              <Plus className="h-3.5 w-3.5" />
              新建 Agent
            </button>
          </div>
        </div>

        {/* Section 1: Local Runtimes Discovery & Auto-Update */}
        <section className="space-y-2.5">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
              <Cpu className="h-3.5 w-3.5 text-sky-400" />
              <span>本机可用运行时（自动探测与更新）</span>
            </div>

            <div className="flex flex-wrap items-center gap-2">
              <label className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1 text-[11px] text-zinc-300 select-none hover:border-zinc-700">
                <input
                  type="checkbox"
                  checked={ade.autoUpdateRuntimes}
                  disabled={togglingAutoUpdate}
                  onChange={(e) => void handleToggleAutoUpdate(e.target.checked)}
                  className="h-3.5 w-3.5 accent-sky-500"
                />
                <span>启动时自动检查并更新</span>
              </label>

              <label
                className="inline-flex cursor-pointer items-center gap-1.5 rounded-lg border border-zinc-800 bg-zinc-900/70 px-2.5 py-1 text-[11px] text-zinc-300 select-none hover:border-zinc-700"
                title="当 Agent 因 5 小时滚动窗口或速率限制中断时，自动解析重置时间并在冷却结束后续接会话继续执行（最多 3 次，超过 6 小时周上限跳过等待）"
              >
                <input
                  type="checkbox"
                  checked={ade.autoResumeOnQuota}
                  disabled={togglingAutoResume}
                  onChange={(e) => void handleToggleAutoResume(e.target.checked)}
                  className="h-3.5 w-3.5 accent-amber-500"
                />
                <span>额度耗尽自动等待续跑</span>
              </label>

              <button
                type="button"
                disabled={anyRuntimeBusy}
                onClick={() => void handleCheckAllRuntimes(false)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-zinc-900 px-2.5 py-1 text-[11px] font-medium text-zinc-300 ring-1 ring-zinc-800 transition hover:bg-zinc-800 disabled:opacity-45"
                title="检查所有已安装 Agent CLI 是否有新版本"
              >
                <RefreshCw
                  className={`h-3 w-3 ${anyRuntimeBusy ? "animate-spin" : ""}`}
                />
                检查更新
              </button>

              <button
                type="button"
                disabled={anyRuntimeBusy}
                onClick={() => void handleCheckAllRuntimes(true)}
                className="inline-flex items-center gap-1.5 rounded-lg bg-sky-500/15 px-2.5 py-1 text-[11px] font-medium text-sky-300 ring-1 ring-sky-500/35 transition hover:bg-sky-500/25 disabled:opacity-45"
                title="立即更新本机所有已安装的 Agent CLI"
              >
                <Download className="h-3 w-3" />
                全部更新
              </button>
            </div>
          </div>

          <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-3">
            {ade.runtimes.map((rt) => {
              const upd: RuntimeUpdateInfo | undefined = runtimeUpdateMap.get(
                rt.provider,
              );
              const isBusy =
                upd?.state === "checking" || upd?.state === "updating";
              const versionText =
                upd?.currentVersion ??
                (rt.versionHint && rt.versionHint !== "本地已就绪"
                  ? rt.versionHint
                  : null);

              return (
                <div
                  key={rt.provider}
                  className={`flex flex-col justify-between gap-2 rounded-xl border p-3 ${
                    rt.available
                      ? "border-emerald-500/25 bg-emerald-500/[0.04]"
                      : "border-zinc-800/80 bg-zinc-900/40 opacity-75"
                  }`}
                >
                  <div className="flex items-start justify-between gap-2">
                    <div className="min-w-0 flex-1">
                      <div className="flex flex-wrap items-center gap-1.5">
                        <span className="text-xs font-semibold text-zinc-100">
                          {rt.displayName}
                        </span>
                        <span
                          className={`rounded px-1.5 py-0.5 font-mono text-[10px] ${
                            rt.available
                              ? "bg-emerald-500/15 text-emerald-300"
                              : "bg-zinc-800 text-zinc-500"
                          }`}
                        >
                          {rt.available ? "在线" : "未检测到"}
                        </span>
                        {versionText && (
                          <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300 ring-1 ring-zinc-800">
                            {versionText}
                          </span>
                        )}
                      </div>
                      <p
                        className="mt-1 truncate font-mono text-[10px] text-zinc-500"
                        title={rt.resolvedPath ?? rt.commandName}
                      >
                        {rt.resolvedPath ?? `CLI: ${rt.commandName}`}
                      </p>
                    </div>
                    {rt.available ? (
                      <button
                        type="button"
                        disabled={isBusy}
                        onClick={() => void handleUpdateSingleRuntime(rt.provider)}
                        title={`手动更新 ${rt.displayName}`}
                        className="inline-flex shrink-0 items-center gap-1 rounded-md bg-zinc-900 px-2 py-1 text-[10px] font-medium text-sky-300 ring-1 ring-zinc-800 transition hover:bg-sky-500/15 hover:ring-sky-500/35 disabled:opacity-50"
                      >
                        {isBusy ? (
                          <Loader2 className="h-3 w-3 animate-spin" />
                        ) : (
                          <ArrowUpCircle className="h-3 w-3" />
                        )}
                        {upd?.state === "updating"
                          ? "更新中"
                          : upd?.state === "checking"
                            ? "检查中"
                            : "更新"}
                      </button>
                    ) : (
                      <XCircle className="h-4 w-4 shrink-0 text-zinc-600" />
                    )}
                  </div>

                  {rt.available && upd && upd.state !== "idle" && (
                    <div className="flex items-center justify-between gap-2 border-t border-zinc-800/60 pt-1.5 text-[10px]">
                      <span
                        className={`truncate ${
                          upd.state === "updated"
                            ? "text-emerald-300"
                            : upd.state === "update_available"
                              ? "text-amber-300"
                              : upd.state === "failed"
                                ? "text-rose-300"
                                : upd.state === "checking" ||
                                    upd.state === "updating"
                                  ? "text-sky-300"
                                  : "text-zinc-400"
                        }`}
                        title={upd.message ?? undefined}
                      >
                        {upd.message ??
                          (upd.state === "up_to_date" ? "已是最新版本" : "")}
                      </span>
                      {upd.state === "up_to_date" && (
                        <CheckCircle2 className="h-3 w-3 shrink-0 text-emerald-400" />
                      )}
                    </div>
                  )}
                </div>
              );
            })}
          </div>
        </section>

        {/* Section 2: Agent Teammates */}
        <section className="space-y-2.5">
          <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
            <Bot className="h-3.5 w-3.5 text-violet-400" />
            <span>Agent 团队成员 ({ade.agents.length})</span>
          </div>
          <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
            {ade.agents.map((agent) => {
              const rt = runtimeMap.get(agent.provider);
              const isSsh = Boolean(agent.ssh?.enabled && agent.ssh.host.trim());
              const isCodexCloud =
                !isSsh &&
                agent.provider === "codex" &&
                Boolean(agent.codexCloud?.enabled);
              const online = isSsh
                ? true
                : agent.provider === "custom"
                  ? Boolean(agent.customCommand.trim())
                  : Boolean(rt?.available);
              const running = activeRunByAgent.get(agent.id);
              const providerMeta = PROVIDER_META[agent.provider];

              return (
                <div
                  key={agent.id}
                  className="flex flex-col justify-between rounded-2xl border border-zinc-800/90 bg-zinc-900/60 p-4 transition hover:border-zinc-700"
                >
                  <div>
                    <div className="flex items-start justify-between gap-2">
                      <div className="flex items-center gap-2.5">
                        <AgentAvatar
                          agent={agent}
                          size="md"
                          working={Boolean(running)}
                        />
                        <div className="min-w-0">
                          <div className="flex items-center gap-1.5">
                            <h3 className="truncate text-sm font-semibold text-zinc-100">
                              {agent.name}
                            </h3>
                            <span
                              className={`h-2 w-2 rounded-full ${
                                online ? "bg-emerald-400" : "bg-zinc-600"
                              }`}
                              title={online ? "运行时就绪" : "运行时离线"}
                            />
                          </div>
                          <p className="truncate text-[11px] text-zinc-400">
                            {agent.role || "研发 Agent"}
                          </p>
                        </div>
                      </div>

                      <div className="flex items-center gap-1">
                        {isSsh && agent.provider !== "custom" && (
                          <button
                            type="button"
                            disabled={Boolean(remoteUpdatingIds[agent.id])}
                            onClick={() => void handleUpdateRemoteAgent(agent)}
                            title="通过 SSH 手动更新远程 Agent CLI"
                            className="rounded-md p-1.5 text-cyan-400 hover:bg-cyan-500/15 hover:text-cyan-200 disabled:opacity-50"
                          >
                            {remoteUpdatingIds[agent.id] ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : (
                              <ArrowUpCircle className="h-3.5 w-3.5" />
                            )}
                          </button>
                        )}
                        <button
                          type="button"
                          onClick={() => openEditAgent(agent)}
                          title="编辑 Agent"
                          className="rounded-md p-1.5 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
                        >
                          <Edit3 className="h-3.5 w-3.5" />
                        </button>
                        <button
                          type="button"
                          onClick={() => {
                            if (
                              window.confirm(`确定删除 Agent「${agent.name}」吗？`)
                            ) {
                              void onDeleteAgent(agent.id);
                            }
                          }}
                          title="删除 Agent"
                          className="rounded-md p-1.5 text-zinc-500 hover:bg-rose-500/15 hover:text-rose-300"
                        >
                          <Trash2 className="h-3.5 w-3.5" />
                        </button>
                      </div>
                    </div>

                    <div className="mt-3 flex flex-wrap items-center gap-1.5">
                      <span
                        className={`rounded-md px-1.5 py-0.5 text-[10px] font-medium ${providerMeta.badgeClass}`}
                      >
                        {providerMeta.label}
                      </span>
                      {isSsh && agent.ssh && (
                        <span
                          className="inline-flex items-center gap-1 rounded-md bg-cyan-500/15 px-1.5 py-0.5 font-mono text-[10px] text-cyan-300 ring-1 ring-cyan-500/30"
                          title={`SSH 远程执行: ${agent.ssh.user ? `${agent.ssh.user}@` : ""}${agent.ssh.host}${agent.ssh.remoteCwd ? ` · ${agent.ssh.remoteCwd}` : ""}`}
                        >
                          <Server className="h-2.5 w-2.5" />
                          {agent.ssh.user && !agent.ssh.host.includes("@")
                            ? `${agent.ssh.user}@${agent.ssh.host}`
                            : agent.ssh.host}
                        </span>
                      )}
                      {isCodexCloud && agent.codexCloud && (
                        <span
                          className="inline-flex items-center gap-1 rounded-md bg-indigo-500/15 px-1.5 py-0.5 font-mono text-[10px] text-indigo-300 ring-1 ring-indigo-500/30"
                          title={`OpenAI Codex Cloud 云主机: ${formatCodexCloudLabel(agent.codexCloud)}`}
                        >
                          <Cloud className="h-2.5 w-2.5" />
                          {formatCodexCloudLabel(agent.codexCloud)}
                        </span>
                      )}
                      {agent.model && (
                        <span className="rounded-md bg-zinc-800 px-1.5 py-0.5 font-mono text-[10px] text-zinc-300">
                          {agent.model}
                        </span>
                      )}
                      {(() => {
                        if (isCodexCloud) return null;
                        const eff = effortSettings(agent.provider, agent.extraArgs).value;
                        if (!eff) return null;
                        return (
                          <span className="rounded-md bg-indigo-500/15 px-1.5 py-0.5 font-mono text-[10px] text-indigo-300 ring-1 ring-indigo-500/30">
                            effort: {eff}
                          </span>
                        );
                      })()}
                      {agent.autoMoveToReview && (
                        <span className="rounded-md bg-zinc-800/80 px-1.5 py-0.5 text-[10px] text-zinc-400">
                          完成后自动 → Review
                        </span>
                      )}
                    </div>

                    {agent.instructions.trim() && (
                      <p className="mt-2.5 line-clamp-3 text-xs leading-relaxed text-zinc-400">
                        {agent.instructions}
                      </p>
                    )}

                    {remoteUpdateFeedback[agent.id] && (
                      <div
                        className={`mt-2.5 rounded-lg px-2.5 py-1.5 text-[10px] ${
                          remoteUpdateFeedback[agent.id].ok
                            ? "bg-emerald-500/12 text-emerald-300 ring-1 ring-emerald-500/25"
                            : "bg-rose-500/12 text-rose-300 ring-1 ring-rose-500/25"
                        }`}
                      >
                        {remoteUpdateFeedback[agent.id].message}
                      </div>
                    )}
                  </div>

                  {running && (
                    <button
                      type="button"
                      onClick={() => onOpenIssue(running.issueId)}
                      className="mt-3 flex items-center justify-between rounded-lg bg-sky-500/15 px-2.5 py-1.5 text-xs text-sky-300 ring-1 ring-sky-500/35 hover:bg-sky-500/25"
                    >
                      <span className="flex items-center gap-1.5">
                        <Loader2 className="h-3.5 w-3.5 animate-spin" />
                        正在执行 {running.issueIdentifier}
                      </span>
                      <span className="text-[10px] underline">查看</span>
                    </button>
                  )}
                </div>
              );
            })}
          </div>
        </section>

        {/* Section 3: Workflow Column Handoffs */}
        <section className="space-y-2.5">
          <div className="flex items-center gap-2 text-xs font-semibold uppercase tracking-wider text-zinc-400">
            <GitMerge className="h-3.5 w-3.5 text-amber-400" />
            <span>工作流列交接规则（Workflow Handoffs）</span>
          </div>
          <div className="rounded-2xl border border-zinc-800/90 bg-zinc-900/40 p-4">
            <p className="mb-3 text-xs text-zinc-400">
              为看板状态列绑定默认接手 Agent：当 Issue 拖入该列时，自动交接负责人（开启「自动派发」时还会自动启动该 Agent）。
            </p>
            <div className="grid grid-cols-1 gap-2.5 sm:grid-cols-2 lg:grid-cols-4">
              {BUILT_IN_STATUS_ORDER.filter(
                (s) => s !== "backlog" && s !== "cancelled" && s !== "done",
              ).map((status) => (
                <label
                  key={status}
                  className="flex flex-col gap-1.5 rounded-xl border border-zinc-800/80 bg-zinc-950/80 p-3"
                >
                  <div className="flex items-center gap-1.5 text-xs font-medium text-zinc-200">
                    <StatusIcon status={status} />
                    <span>{STATUS_META[status].label}</span>
                    <span className="text-[11px] text-zinc-500">
                      {STATUS_META[status].zhLabel}
                    </span>
                  </div>
                  <select
                    value={ade.handoffs[status] ?? ""}
                    onChange={(e) =>
                      handleHandoffChange(status, e.target.value)
                    }
                    className="rounded-lg border border-zinc-800 bg-zinc-900 px-2 py-1.5 text-xs text-zinc-200 outline-none focus:border-sky-500"
                  >
                    <option value="">不自动交接</option>
                    {ade.agents.map((a) => (
                      <option key={a.id} value={a.id}>
                        🤖 {a.name}
                      </option>
                    ))}
                  </select>
                </label>
              ))}
            </div>
          </div>
        </section>

        {/* Section 4: Recent Agent Runs */}
        {ade.runs.length > 0 && (
          <section className="space-y-2.5">
            <div className="text-xs font-semibold uppercase tracking-wider text-zinc-400">
              近期运行记录 ({ade.runs.length})
            </div>
            <div className="overflow-hidden rounded-2xl border border-zinc-800/90 bg-zinc-900/40">
              <div className="divide-y divide-zinc-800/70">
                {ade.runs.slice(0, 12).map((run) => (
                  <div
                    key={run.runId}
                    onClick={() => onOpenIssue(run.issueId)}
                    className="flex cursor-pointer items-center justify-between gap-3 px-4 py-2.5 text-xs transition hover:bg-zinc-900/80"
                  >
                    <div className="flex min-w-0 items-center gap-2.5">
                      <span className="rounded bg-zinc-800 px-1.5 py-0.5 font-mono text-[11px] text-sky-300">
                        {run.issueIdentifier}
                      </span>
                      <span className="font-medium text-zinc-200">
                        {run.agentName}
                      </span>
                      <span className="rounded bg-zinc-900 px-1.5 py-0.5 font-mono text-[10px] text-zinc-500">
                        {run.provider} · {run.trigger}
                      </span>
                    </div>
                    <div className="flex shrink-0 items-center gap-3 text-[11px] text-zinc-500">
                      <span>{run.changedFiles.length} 文件变更</span>
                      <span className="font-mono">
                        {formatDurationMs(run.startedAtMs, run.endedAtMs)}
                      </span>
                      <span>{formatRelativeTime(run.startedAtMs)}</span>
                      <span
                        className={`rounded px-1.5 py-0.5 text-[10px] font-medium ${
                          run.status === "succeeded"
                            ? "bg-emerald-500/15 text-emerald-300"
                            : run.status === "running"
                              ? "bg-sky-500/15 text-sky-300"
                              : run.status === "failed"
                                ? "bg-rose-500/15 text-rose-300"
                                : "bg-zinc-800 text-zinc-400"
                        }`}
                      >
                        {run.status}
                      </span>
                    </div>
                  </div>
                ))}
              </div>
            </div>
          </section>
        )}
      </div>

      {/* Create / Edit Agent Modal */}
      {editing && (
        <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/70 p-4 backdrop-blur-xs">
          <form
            onSubmit={handleSave}
            className="max-h-[90vh] w-full max-w-xl overflow-y-auto rounded-2xl border border-zinc-800 bg-zinc-950 p-5 shadow-2xl"
          >
            <div className="flex items-start justify-between gap-3">
              <div>
                <h3 className="text-sm font-semibold text-zinc-100">
                  {editing.id ? "编辑 Agent 成员" : "新建 Agent 成员"}
                </h3>
                <p className="mt-0.5 text-xs text-zinc-400">
                  配置 Agent 的运行位置（本机 CLI、Codex Cloud 云主机或 SSH 远程）、CLI 提供商与模型
                </p>
              </div>
              <button
                type="button"
                onClick={() => setEditing(null)}
                className="rounded-md p-1 text-zinc-500 hover:bg-zinc-800 hover:text-zinc-200"
              >
                <X className="h-4 w-4" />
              </button>
            </div>

            <div className="mt-4 space-y-3">
              {/* Execution Location Toggle: Local vs Codex Cloud vs SSH Remote */}
              <div className="space-y-2 rounded-xl border border-zinc-800/90 bg-zinc-900/40 p-3">
                <div className="flex flex-wrap items-center justify-between gap-2">
                  <span className="text-xs font-medium text-zinc-200">
                    执行位置
                  </span>
                  <div className="inline-flex rounded-lg border border-zinc-800 bg-zinc-950 p-0.5 text-[11px]">
                    <button
                      type="button"
                      onClick={handleSelectLocalMode}
                      className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                        !editing.ssh?.enabled &&
                        !(editing.provider === "codex" && editing.codexCloud?.enabled)
                          ? "bg-zinc-800 text-zinc-100"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      <Laptop className="h-3 w-3" />
                      本机 CLI
                    </button>
                    <button
                      type="button"
                      onClick={handleEnableCodexCloudMode}
                      className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                        !editing.ssh?.enabled &&
                        editing.provider === "codex" &&
                        editing.codexCloud?.enabled
                          ? "bg-indigo-500/20 text-indigo-200 ring-1 ring-indigo-500/40"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                      title="使用官方 OpenAI Codex Cloud 云端容器执行（codex exec --cloud），支持单台默认环境及多台云环境按 Agent 隔离"
                    >
                      <Cloud className="h-3 w-3" />
                      Codex Cloud
                    </button>
                    <button
                      type="button"
                      onClick={handleEnableSshMode}
                      className={`inline-flex items-center gap-1.5 rounded-md px-2.5 py-1 font-medium transition ${
                        editing.ssh?.enabled
                          ? "bg-cyan-500/20 text-cyan-200 ring-1 ring-cyan-500/40"
                          : "text-zinc-400 hover:text-zinc-200"
                      }`}
                    >
                      <Server className="h-3 w-3" />
                      SSH 远程
                    </button>
                  </div>
                </div>

                {!editing.ssh?.enabled &&
                  editing.provider === "codex" &&
                  editing.codexCloud?.enabled && (
                    <div className="space-y-2.5 border-t border-zinc-800/80 pt-2.5">
                      {savedCloudEnvs.length > 0 && (
                        <div className="space-y-1.5">
                          <div className="flex items-center justify-between gap-2">
                            <span className="text-[11px] font-medium text-zinc-300">
                              选择 Codex Cloud 云环境（自动从本机 Codex App 同步）
                            </span>
                            <div className="flex items-center gap-1">
                              <button
                                type="button"
                                disabled={loadingCloudEnvs}
                                onClick={() => void refreshCodexCloudEnvs()}
                                title="重新从本机 Codex App 同步云环境列表"
                                className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium text-zinc-400 transition hover:bg-zinc-800 hover:text-zinc-200 disabled:opacity-50"
                              >
                                <RefreshCw
                                  className={`h-2.5 w-2.5 ${loadingCloudEnvs ? "animate-spin" : ""}`}
                                />
                                刷新
                              </button>
                              <button
                                type="button"
                                onClick={handleStartCustomCloudEnv}
                                className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium text-indigo-300 transition hover:bg-indigo-500/15"
                              >
                                <Plus className="h-3 w-3" />
                                手动填写
                              </button>
                            </div>
                          </div>

                          <div className="space-y-1.5">
                            {savedCloudEnvs.map((env) => {
                              const active = selectedCloudEnvKey === env.key;
                              return (
                                <button
                                  key={env.key}
                                  type="button"
                                  onClick={() => handleSelectSavedCloudEnv(env)}
                                  title={
                                    env.cloud.envId
                                      ? `Environment ID: ${env.cloud.envId}`
                                      : "OpenAI 账号默认空白云环境"
                                  }
                                  className={`flex w-full items-center justify-between gap-2 rounded-lg border px-2.5 py-2 text-left transition ${
                                    active
                                      ? "border-indigo-500/50 bg-indigo-500/12 text-indigo-100"
                                      : "border-zinc-800 bg-zinc-950/80 text-zinc-300 hover:border-zinc-700 hover:bg-zinc-900"
                                  }`}
                                >
                                  <div className="min-w-0 flex-1">
                                    <div className="flex flex-wrap items-center gap-1.5">
                                      <Cloud className="h-3 w-3 shrink-0 text-indigo-400" />
                                      <span className="truncate text-[11.5px] font-medium">
                                        {env.displayLabel}
                                      </span>
                                      {env.discovered && !env.isDefault && (
                                        <span className="rounded bg-emerald-500/15 px-1.5 py-0.5 text-[9.5px] text-emerald-300">
                                          已自动识别 ID
                                        </span>
                                      )}
                                      {env.isDefault && (
                                        <span className="rounded bg-zinc-800 px-1.5 py-0.5 text-[9.5px] text-zinc-400">
                                          无仓库默认环境
                                        </span>
                                      )}
                                    </div>
                                    <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-zinc-400">
                                      {env.repositories.length > 0 && (
                                        <span className="truncate font-mono text-indigo-300/90">
                                          仓库: {env.repositories.join(", ")}
                                        </span>
                                      )}
                                      {env.agentNames.length > 0 && (
                                        <span className="truncate text-zinc-500">
                                          已有 Agent: {env.agentNames.join("、")}
                                        </span>
                                      )}
                                    </div>
                                  </div>
                                  {active && (
                                    <Check className="h-3.5 w-3.5 shrink-0 text-indigo-300" />
                                  )}
                                </button>
                              );
                            })}
                          </div>

                          {selectedCloudEnvKey && !showManualCloudForm && (
                            <div className="flex items-center justify-end pt-0.5">
                              <button
                                type="button"
                                onClick={() => setShowManualCloudForm(true)}
                                className="text-[11px] text-zinc-400 underline-offset-2 transition hover:text-zinc-200 hover:underline"
                              >
                                查看 / 修改别名与 Environment ID
                              </button>
                            </div>
                          )}
                        </div>
                      )}

                      {(showManualCloudForm || savedCloudEnvs.length === 0) && (
                        <div
                          className={`space-y-2 ${
                            savedCloudEnvs.length > 0
                              ? "border-t border-zinc-800/70 pt-2.5"
                              : ""
                          }`}
                        >
                          {savedCloudEnvs.length > 0 && selectedCloudEnvKey && (
                            <div className="flex items-center justify-between">
                              <span className="text-[11px] text-zinc-400">
                                云环境配置（多台云机按 Environment ID 独立隔离会话）
                              </span>
                              <button
                                type="button"
                                onClick={() => setShowManualCloudForm(false)}
                                className="text-[11px] text-zinc-500 hover:text-zinc-300"
                              >
                                收起
                              </button>
                            </div>
                          )}

                          <div className="grid grid-cols-2 gap-2.5">
                            <label className="space-y-1">
                              <span className="text-[11px] text-zinc-300">
                                云主机别名（可选）
                              </span>
                              <input
                                type="text"
                                value={editing.codexCloud.label}
                                onChange={(e) =>
                                  updateEditingCloud({ label: e.target.value })
                                }
                                placeholder="例如：主云主机 / UE5 编译云机"
                                className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-indigo-500"
                              />
                            </label>
                            <label className="space-y-1">
                              <span className="text-[11px] text-zinc-300">
                                Environment ID（单台可留空）
                              </span>
                              <input
                                type="text"
                                value={editing.codexCloud.envId}
                                onChange={(e) =>
                                  updateEditingCloud({ envId: e.target.value })
                                }
                                placeholder="留空用账户默认；多台填 env_xxx"
                                className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-indigo-500"
                              />
                            </label>
                          </div>
                        </div>
                      )}

                      <p className="text-[10.5px] leading-relaxed text-zinc-400">
                        通过官方 <code className="font-mono text-indigo-300">codex exec --cloud</code>{" "}
                        在 OpenAI 云容器中运行并同步至 Codex App。仅有一台云机时 Environment ID 留空即可；后续增加多台云环境时，为不同 Agent 分别绑定对应 Environment ID 即可并行互不串台。
                      </p>
                    </div>
                  )}

                {editing.ssh?.enabled && (
                  <div className="space-y-2.5 border-t border-zinc-800/80 pt-2.5">
                    {savedRemoteMachines.length > 0 && (
                      <div className="space-y-1.5">
                        <div className="flex items-center justify-between gap-2">
                          <span className="text-[11px] font-medium text-zinc-300">
                            选择已加入的远程机器
                          </span>
                          <button
                            type="button"
                            onClick={handleStartCustomRemoteMachine}
                            className="inline-flex items-center gap-1 rounded-md px-1.5 py-0.5 text-[10.5px] font-medium text-cyan-300 transition hover:bg-cyan-500/15"
                          >
                            <Plus className="h-3 w-3" />
                            配置新机器
                          </button>
                        </div>

                        <div className="space-y-1.5">
                          {savedRemoteMachines.map((machine) => {
                            const active =
                              selectedRemoteMachineKey === machine.key;
                            return (
                              <button
                                key={machine.key}
                                type="button"
                                onClick={() =>
                                  handleSelectSavedMachine(machine)
                                }
                                className={`flex w-full items-center justify-between gap-2 rounded-lg border px-2.5 py-2 text-left transition ${
                                  active
                                    ? "border-cyan-500/50 bg-cyan-500/12 text-cyan-100"
                                    : "border-zinc-800 bg-zinc-950/80 text-zinc-300 hover:border-zinc-700 hover:bg-zinc-900"
                                }`}
                              >
                                <div className="min-w-0 flex-1">
                                  <div className="flex items-center gap-1.5">
                                    <Server className="h-3 w-3 shrink-0 text-cyan-400" />
                                    <span className="truncate font-mono text-[11px] font-medium">
                                      {machine.displayHost}
                                    </span>
                                  </div>
                                  <div className="mt-0.5 flex flex-wrap items-center gap-x-2 gap-y-0.5 text-[10px] text-zinc-400">
                                    <span className="truncate font-mono">
                                      目录: {machine.ssh.remoteCwd || "~"}
                                    </span>
                                    <span className="truncate text-zinc-500">
                                      已有 Agent: {machine.agentNames.join("、")}
                                    </span>
                                  </div>
                                </div>
                                {active && (
                                  <Check className="h-3.5 w-3.5 shrink-0 text-cyan-300" />
                                )}
                              </button>
                            );
                          })}
                        </div>

                        {selectedRemoteMachineKey && !showManualSshForm && (
                          <div className="flex items-center justify-between gap-2 pt-0.5">
                            <button
                              type="button"
                              onClick={() => setShowManualSshForm(true)}
                              className="text-[11px] text-zinc-400 underline-offset-2 transition hover:text-zinc-200 hover:underline"
                            >
                              修改连接参数 / 工作目录
                            </button>
                            <button
                              type="button"
                              disabled={testingSsh || !editing.ssh.host.trim()}
                              onClick={() => void handleTestSsh()}
                              className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-zinc-800 px-2.5 py-1 text-[11px] font-medium text-cyan-200 ring-1 ring-cyan-500/30 transition hover:bg-zinc-700 disabled:opacity-45"
                            >
                              {testingSsh ? (
                                <Loader2 className="h-3 w-3 animate-spin" />
                              ) : (
                                <PlugZap className="h-3 w-3" />
                              )}
                              测试连接
                            </button>
                          </div>
                        )}
                      </div>
                    )}

                    {(showManualSshForm || savedRemoteMachines.length === 0) && (
                      <div
                        className={`space-y-2.5 ${
                          savedRemoteMachines.length > 0
                            ? "border-t border-zinc-800/70 pt-2.5"
                            : ""
                        }`}
                      >
                        {savedRemoteMachines.length > 0 &&
                          selectedRemoteMachineKey && (
                            <div className="flex items-center justify-between">
                              <span className="text-[11px] text-zinc-400">
                                连接详情（可调整工作目录等参数）
                              </span>
                              <button
                                type="button"
                                onClick={() => setShowManualSshForm(false)}
                                className="text-[11px] text-zinc-500 hover:text-zinc-300"
                              >
                                收起
                              </button>
                            </div>
                          )}

                        {sshConfigHosts.length > 0 && (
                          <div className="flex items-center gap-2">
                            <span className="shrink-0 text-[11px] text-zinc-400">
                              快速填入 ~/.ssh/config:
                            </span>
                            <select
                              value=""
                              onChange={(e) => {
                                if (e.target.value) {
                                  handleApplySshConfigHost(e.target.value);
                                }
                              }}
                              className="min-w-0 flex-1 rounded-lg border border-zinc-800 bg-zinc-950 px-2 py-1 font-mono text-[11px] text-zinc-200 outline-none focus:border-cyan-500"
                            >
                              <option value="">选择已有 SSH 主机别名...</option>
                              {sshConfigHosts.map((h) => (
                                <option key={h.alias} value={h.alias}>
                                  {h.alias}
                                  {h.hostName
                                    ? ` (${h.user ? `${h.user}@` : ""}${h.hostName}${h.port ? `:${h.port}` : ""})`
                                    : ""}
                                </option>
                              ))}
                            </select>
                          </div>
                        )}

                        <div className="grid grid-cols-3 gap-2.5">
                          <label className="col-span-2 space-y-1">
                            <span className="text-[11px] text-zinc-300">
                              SSH 主机 / 别名 *
                            </span>
                            <input
                              type="text"
                              required
                              value={editing.ssh.host}
                              onChange={(e) =>
                                updateEditingSsh({ host: e.target.value })
                              }
                              placeholder="例如：dev-linux 或 10.0.0.8"
                              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-cyan-500"
                            />
                          </label>
                          <label className="space-y-1">
                            <span className="text-[11px] text-zinc-300">
                              端口
                            </span>
                            <input
                              type="number"
                              min={1}
                              max={65535}
                              value={editing.ssh.port ?? ""}
                              onChange={(e) => {
                                const raw = e.target.value.trim();
                                const n = raw ? Number(raw) : null;
                                updateEditingSsh({
                                  port: n && Number.isFinite(n) ? n : null,
                                });
                              }}
                              placeholder="默认 22"
                              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-cyan-500"
                            />
                          </label>
                        </div>

                        <div className="grid grid-cols-2 gap-2.5">
                          <label className="space-y-1">
                            <span className="text-[11px] text-zinc-300">
                              用户名（可选）
                            </span>
                            <input
                              type="text"
                              value={editing.ssh.user}
                              onChange={(e) =>
                                updateEditingSsh({ user: e.target.value })
                              }
                              placeholder="留空走 ~/.ssh/config"
                              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-cyan-500"
                            />
                          </label>
                          <label className="space-y-1">
                            <span className="text-[11px] text-zinc-300">
                              私钥路径 -i（可选）
                            </span>
                            <input
                              type="text"
                              value={editing.ssh.identityFile}
                              onChange={(e) =>
                                updateEditingSsh({
                                  identityFile: e.target.value,
                                })
                              }
                              placeholder="留空走 ssh-agent"
                              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-cyan-500"
                            />
                          </label>
                        </div>

                        <div className="flex items-end gap-2">
                          <label className="min-w-0 flex-1 space-y-1">
                            <span className="text-[11px] text-zinc-300">
                              远程工作目录
                            </span>
                            <input
                              type="text"
                              value={editing.ssh.remoteCwd}
                              onChange={(e) =>
                                updateEditingSsh({ remoteCwd: e.target.value })
                              }
                              placeholder="例如：/data/project 或 ~/workspace/project（留空为 ~）"
                              className="w-full rounded-lg border border-zinc-800 bg-zinc-950 px-2.5 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-cyan-500"
                            />
                          </label>
                          <button
                            type="button"
                            disabled={testingSsh || !editing.ssh.host.trim()}
                            onClick={() => void handleTestSsh()}
                            className="inline-flex shrink-0 items-center gap-1.5 rounded-lg bg-zinc-800 px-3 py-1.5 text-xs font-medium text-cyan-200 ring-1 ring-cyan-500/30 transition hover:bg-zinc-700 disabled:opacity-45"
                          >
                            {testingSsh ? (
                              <Loader2 className="h-3.5 w-3.5 animate-spin" />
                            ) : (
                              <PlugZap className="h-3.5 w-3.5" />
                            )}
                            测试连接
                          </button>
                        </div>
                      </div>
                    )}

                    {sshTestResult && (
                      <div
                        className={`rounded-lg px-2.5 py-1.5 text-[11px] leading-relaxed ${
                          sshTestResult.ok
                            ? "bg-emerald-500/12 text-emerald-300 ring-1 ring-emerald-500/30"
                            : "bg-rose-500/12 text-rose-300 ring-1 ring-rose-500/30"
                        }`}
                      >
                        {sshTestResult.message}
                      </div>
                    )}
                  </div>
                )}
              </div>

              <div className="grid grid-cols-2 gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">名称</span>
                  <input
                    type="text"
                    required
                    value={editing.name}
                    onChange={(e) =>
                      setEditing({ ...editing, name: e.target.value })
                    }
                    placeholder="例如：Coder"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">职责定位</span>
                  <input
                    type="text"
                    value={editing.role}
                    onChange={(e) =>
                      setEditing({ ...editing, role: e.target.value })
                    }
                    placeholder="例如：TS / Gameplay 开发"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
              </div>

              <div className="grid grid-cols-2 items-start gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">CLI 提供商</span>
                  <select
                    value={editing.provider}
                    onChange={(e) => {
                      const nextProvider = e.target.value as AgentProvider;
                      setSshTestResult(null);
                      setEditing({
                        ...editing,
                        provider: nextProvider,
                        codexCloud:
                          nextProvider === "codex"
                            ? editing.codexCloud
                            : {
                                ...(editing.codexCloud ??
                                  emptyCodexCloudConfig(false)),
                                enabled: false,
                              },
                        extraArgs: effortSettings(editing.provider, editing.extraArgs).apply(""),
                        model:
                          nextProvider === editing.provider
                            ? editing.model
                            : "",
                      });
                    }}
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                  >
                    {PROVIDERS.map((p) => {
                      const online = runtimeMap.get(p)?.available;
                      const suffix = editing.ssh?.enabled
                        ? " (远程)"
                        : p !== "custom"
                          ? online
                            ? " (在线)"
                            : " (离线)"
                          : "";
                      return (
                        <option key={p} value={p}>
                          {PROVIDER_META[p].label}
                          {suffix}
                        </option>
                      );
                    })}
                  </select>
                </label>

                <ModelPicker
                  provider={editing.provider}
                  customCommand={editing.customCommand ?? ""}
                  ssh={editing.ssh}
                  value={editing.model ?? ""}
                  onChange={(model) => setEditing({ ...editing, model })}
                  onCatalogChange={setActiveModelCatalog}
                />
                {(() => {
                  const isCloud =
                    !editing.ssh?.enabled &&
                    editing.provider === "codex" &&
                    Boolean(editing.codexCloud?.enabled);
                  if (isCloud) {
                    return (
                      <label className="space-y-1">
                        <span className="text-xs text-zinc-300">推理强度（Effort）</span>
                        <select
                          disabled
                          value=""
                          title="官方 codex exec --cloud 暂不支持通过本地 -c 覆盖推理强度，将使用云端环境默认配置"
                          className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-400 opacity-60"
                        >
                          <option value="">Codex Cloud 跟随云端默认（CLI 暂不支持传参）</option>
                        </select>
                      </label>
                    );
                  }
                  const catalogMatches =
                    activeModelCatalog?.provider === editing.provider
                      ? activeModelCatalog
                      : null;
                  const targetModelId =
                    editing.model?.trim() || catalogMatches?.currentModelId || "";
                  const selectedModelMeta =
                    catalogMatches?.models.find((m) => m.id === targetModelId) ?? null;
                  const effort = effortSettings(
                    editing.provider,
                    editing.extraArgs,
                    selectedModelMeta,
                  );
                  if (!effort.levels.length) return null;
                  return (
                    <label className="space-y-1">
                      <span className="text-xs text-zinc-300">推理强度（Effort）</span>
                      <select
                        className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-2.5 py-1.5 text-xs text-zinc-100 outline-none focus:border-sky-500"
                        value={effort.value}
                        onChange={(e) => setEditing({ ...editing, extraArgs: effort.apply(e.target.value) })}
                      >
                        <option value="">
                          {effort.defaultEffort
                            ? `模型默认 (${effort.defaultEffort})`
                            : "模型默认"}
                        </option>
                        {effort.levels.map(level => <option key={level} value={level}>{level}</option>)}
                      </select>
                    </label>
                  );
                })()}
              </div>

              {editing.provider === "custom" && (
                <label className="block space-y-1">
                  <span className="text-xs text-zinc-300">自定义 CLI 命令</span>
                  <input
                    type="text"
                    required
                    value={editing.customCommand ?? ""}
                    onChange={(e) =>
                      setEditing({ ...editing, customCommand: e.target.value })
                    }
                    placeholder="例如：python D:\\Tools\\my_agent.py"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>
              )}

              <div className="grid grid-cols-2 gap-3">
                <label className="space-y-1">
                  <span className="text-xs text-zinc-300">附加 CLI 参数</span>
                  <input
                    type="text"
                    value={editing.extraArgs ?? ""}
                    onChange={(e) =>
                      setEditing({ ...editing, extraArgs: e.target.value })
                    }
                    placeholder="可选，如 --mode=plan"
                    className="w-full rounded-lg border border-zinc-800 bg-zinc-900 px-3 py-1.5 font-mono text-xs text-zinc-100 outline-none focus:border-sky-500"
                  />
                </label>

                <div className="space-y-1">
                  <span className="text-xs text-zinc-300">头像主题色</span>
                  <div className="flex items-center gap-1.5 pt-1">
                    {AVATAR_COLORS.map((c) => {
                      const pal = AVATAR_COLOR_MAP[c];
                      const active = editing.avatarColor === c;
                      return (
                        <button
                          key={c}
                          type="button"
                          onClick={() =>
                            setEditing({ ...editing, avatarColor: c })
                          }
                          className={`h-6 w-6 rounded-md ring-1 ${pal.bg} ${pal.ring} ${
                            active ? "scale-110 ring-2 ring-white" : "opacity-75"
                          }`}
                        />
                      );
                    })}
                  </div>
                </div>
              </div>

              <label className="block space-y-1">
                <span className="text-xs text-zinc-300">
                  附加指令（可选）
                </span>
                <textarea
                  rows={3}
                  value={editing.instructions}
                  onChange={(e) =>
                    setEditing({ ...editing, instructions: e.target.value })
                  }
                  placeholder="默认留空即可（Agent CLI 已自带系统提示词与项目规则）；仅在需要额外约束时填写..."
                  className="w-full resize-none rounded-xl border border-zinc-800 bg-zinc-900 px-3 py-2 text-xs leading-relaxed text-zinc-200 outline-none focus:border-sky-500"
                />
              </label>

              <label className="flex cursor-pointer items-center justify-between rounded-xl border border-zinc-800 bg-zinc-900/60 px-3 py-2 text-xs text-zinc-200">
                <span>执行成功后自动将 Issue 从 In Progress 移至 In Review</span>
                <input
                  type="checkbox"
                  checked={editing.autoMoveToReview ?? true}
                  onChange={(e) =>
                    setEditing({
                      ...editing,
                      autoMoveToReview: e.target.checked,
                    })
                  }
                  className="h-4 w-4 accent-sky-500"
                />
              </label>
            </div>

            <div className="mt-5 flex justify-end gap-2">
              <button
                type="button"
                onClick={() => setEditing(null)}
                className="rounded-lg bg-zinc-800 px-3.5 py-1.5 text-xs font-medium text-zinc-300 hover:bg-zinc-700"
              >
                取消
              </button>
              <button
                type="submit"
                disabled={saving || !editing.name.trim()}
                className="rounded-lg bg-sky-500 px-4 py-1.5 text-xs font-semibold text-zinc-950 transition hover:bg-sky-400 disabled:opacity-50"
              >
                {saving ? "保存中..." : "保存 Agent"}
              </button>
            </div>
          </form>
        </div>
      )}
    </div>
  );
}
