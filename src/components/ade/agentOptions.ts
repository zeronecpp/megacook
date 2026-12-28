import type { AgentProvider, ModelOption } from "../../types";

// Keep the original token text (including quoting) when editing unrelated flags.
function option(args: string, flag: string, configKey?: string) {
  const tokens = args.match(/(?:[^\s"]+|"[^"]*"?)+/g) ?? [];
  const rest: string[] = [];
  let explicit = "";
  let configured = "";
  for (let i = 0; i < tokens.length; i++) {
    const token = tokens[i];
    const name = token.split("=", 1)[0];
    const isConfig = configKey && (name === "-c" || name === "--config");
    if (name !== flag && !isConfig) {
      rest.push(token);
      continue;
    }
    const separate = name === token;
    const raw = separate ? tokens[i + 1] : token.slice(name.length + 1);
    const value = raw?.replaceAll('"', "").replace(/^'|'$/g, "") ?? "";
    if (!value || (isConfig && !value.startsWith(configKey + "="))) {
      rest.push(token);
      continue;
    }
    if (separate) i++;
    if (isConfig) configured = value.slice(configKey!.length + 1).replace(/^'|'$/g, "");
    else explicit = value;
  }
  const prefix = configKey ? "-c " + configKey + "=" : flag + " ";
  return {
    value: explicit || configured,
    apply: (value: string) => [...rest, ...(value ? [prefix + value] : [])].join(" "),
  };
}

export function effortSettings(provider: AgentProvider, args = "", model?: ModelOption | null) {
  const codex = provider === "codex";
  if (!codex && provider !== "claude") {
    return { levels: [] as string[], value: "", apply: () => args, defaultEffort: null };
  }
  const setting = option(args, "--effort", codex ? "model_reasoning_effort" : undefined);
  const advertised = codex ? model?.supportedReasoningEfforts?.filter(Boolean) : null;
  const levels = advertised?.length ? advertised : codex
    ? ["low", "medium", "high", "xhigh", "max"]
    : ["low", "medium", "high", "max"];
  if (setting.value && !levels.includes(setting.value)) levels.push(setting.value);
  return { ...setting, levels, defaultEffort: codex ? model?.defaultReasoningEffort : null };
}

export function speedSettings(args = "") {
  const setting = option(args, "--service-tier", "service_tier");
  const value = setting.value === "priority" ? "fast" : setting.value;
  const labels: Record<string, string> = { default: "Standard", fast: "Fast" };
  if (value && !Object.hasOwn(labels, value)) labels[value] = value;
  return { ...setting, value, labels };
}

export function clearProviderOptions(provider: AgentProvider, args = "") {
  const rest = effortSettings(provider, args).apply("");
  return provider === "codex" ? speedSettings(rest).apply("") : rest;
}
