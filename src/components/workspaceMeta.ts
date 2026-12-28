import type {
  AgentProfile,
  WorkspaceEntry,
  WorkspaceKind,
  WorkspaceTarget,
} from "../types";

export const WORKSPACE_COLOR_OPTIONS: Array<{
  id: string;
  label: string;
  dot: string;
  pill: string;
  ring: string;
}> = [
  {
    id: "sky",
    label: "天蓝",
    dot: "bg-sky-400",
    pill: "bg-sky-500/12 text-sky-300 ring-sky-500/30",
    ring: "ring-sky-500/40",
  },
  {
    id: "emerald",
    label: "翠绿",
    dot: "bg-emerald-400",
    pill: "bg-emerald-500/12 text-emerald-300 ring-emerald-500/30",
    ring: "ring-emerald-500/40",
  },
  {
    id: "violet",
    label: "紫罗兰",
    dot: "bg-violet-400",
    pill: "bg-violet-500/12 text-violet-300 ring-violet-500/30",
    ring: "ring-violet-500/40",
  },
  {
    id: "amber",
    label: "琥珀",
    dot: "bg-amber-400",
    pill: "bg-amber-500/12 text-amber-300 ring-amber-500/30",
    ring: "ring-amber-500/40",
  },
  {
    id: "rose",
    label: "玫红",
    dot: "bg-rose-400",
    pill: "bg-rose-500/12 text-rose-300 ring-rose-500/30",
    ring: "ring-rose-500/40",
  },
  {
    id: "cyan",
    label: "青色",
    dot: "bg-cyan-400",
    pill: "bg-cyan-500/12 text-cyan-300 ring-cyan-500/30",
    ring: "ring-cyan-500/40",
  },
  {
    id: "indigo",
    label: "靛蓝",
    dot: "bg-indigo-400",
    pill: "bg-indigo-500/12 text-indigo-300 ring-indigo-500/30",
    ring: "ring-indigo-500/40",
  },
  {
    id: "orange",
    label: "橙色",
    dot: "bg-orange-400",
    pill: "bg-orange-500/12 text-orange-300 ring-orange-500/30",
    ring: "ring-orange-500/40",
  },
];

export function getWorkspaceColorMeta(color?: string | null) {
  return (
    WORKSPACE_COLOR_OPTIONS.find((c) => c.id === color) ??
    WORKSPACE_COLOR_OPTIONS[0]
  );
}

export function workspaceKindLabel(kind: WorkspaceKind): string {
  switch (kind) {
    case "local":
      return "本地目录";
    case "ssh":
      return "SSH 远程";
    case "codex_cloud":
      return "Codex Cloud";
  }
}

export function formatWorkspaceTargetSummary(target: WorkspaceTarget): string {
  switch (target.kind) {
    case "local":
      return target.rootPath || "未配置路径";
    case "ssh": {
      const userPrefix =
        target.user && !target.host.includes("@") ? `${target.user}@` : "";
      const portSuffix = target.port ? `:${target.port}` : "";
      const dirSuffix = target.remoteCwd ? `:${target.remoteCwd}` : "";
      return `${userPrefix}${target.host}${portSuffix}${dirSuffix}`;
    }
    case "codex_cloud": {
      const label = target.label.trim();
      const envId = target.envId.trim();
      if (label) return label;
      if (envId && envId !== "asenvcfg_base") {
        return envId.length > 26 ? `…${envId.slice(-18)}` : envId;
      }
      return "Default Cloud";
    }
  }
}

export function isAgentCompatibleWithWorkspace(
  agent: AgentProfile,
  workspace?: WorkspaceEntry | null,
): boolean {
  if (!workspace) return true;
  if (workspace.target.kind === "codex_cloud") {
    return agent.provider === "codex";
  }
  return true;
}

export function filterCompatibleAgents(
  agents: AgentProfile[],
  workspace?: WorkspaceEntry | null,
): AgentProfile[] {
  return agents.filter((a) => isAgentCompatibleWithWorkspace(a, workspace));
}
