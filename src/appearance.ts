export type ThemePreset = "obsidian" | "midnight" | "warm" | "daylight";
export type AccentPreset = "sky" | "violet" | "emerald" | "amber" | "rose";
export type FontFamilyPreset = "system" | "clean" | "mono";

export interface AppearanceSettings {
  /** Root html font-size in px (14..22). Default 18 (112.5%) for comfortable readability. */
  fontSize: number;
  /** Code, terminal log & diff font-size in px (11..20). */
  codeFontSize: number;
  theme: ThemePreset;
  accent: AccentPreset;
  fontFamily: FontFamilyPreset;
  reduceMotion: boolean;
}

export const DEFAULT_APPEARANCE: AppearanceSettings = {
  fontSize: 18,
  codeFontSize: 14,
  theme: "obsidian",
  accent: "sky",
  fontFamily: "system",
  reduceMotion: false,
};

export const FONT_SIZE_MIN = 14;
export const FONT_SIZE_MAX = 22;
export const CODE_FONT_SIZE_MIN = 11;
export const CODE_FONT_SIZE_MAX = 20;

export const FONT_SIZE_PRESETS: Array<{
  label: string;
  size: number;
  hint: string;
}> = [
  { label: "紧凑", size: 15, hint: "94%" },
  { label: "标准", size: 16, hint: "100%" },
  { label: "舒适", size: 18, hint: "113%" },
  { label: "大号", size: 20, hint: "125%" },
  { label: "超大", size: 22, hint: "138%" },
];

export const THEME_OPTIONS: Array<{
  id: ThemePreset;
  label: string;
  description: string;
  swatches: [string, string, string];
}> = [
  {
    id: "obsidian",
    label: "曜石黑",
    description: "经典中性深色",
    swatches: ["#09090b", "#18181b", "#e4e4e7"],
  },
  {
    id: "midnight",
    label: "深邃蓝灰",
    description: "冷色调护眼深色",
    swatches: ["#0b1120", "#131c31", "#e2e8f0"],
  },
  {
    id: "warm",
    label: "暖炭灰",
    description: "低蓝光柔和深色",
    swatches: ["#141210", "#1f1c19", "#ebe6df"],
  },
  {
    id: "daylight",
    label: "柔和浅色",
    description: "明亮高对比浅色",
    swatches: ["#f8fafc", "#ffffff", "#0f172a"],
  },
];

export const ACCENT_OPTIONS: Array<{
  id: AccentPreset;
  label: string;
  swatch: string;
}> = [
  { id: "sky", label: "天空蓝", swatch: "#38bdf8" },
  { id: "violet", label: "极光紫", swatch: "#a78bfa" },
  { id: "emerald", label: "翡翠绿", swatch: "#34d399" },
  { id: "amber", label: "琥珀金", swatch: "#fbbf24" },
  { id: "rose", label: "珊瑚粉", swatch: "#fb7185" },
];

export const FONT_FAMILY_OPTIONS: Array<{
  id: FontFamilyPreset;
  label: string;
  preview: string;
}> = [
  { id: "system", label: "系统默认", preview: "Inter / 微软雅黑" },
  { id: "clean", label: "清晰无衬线", preview: "Segoe UI / 微软雅黑" },
  { id: "mono", label: "极客等宽", preview: "JetBrains Mono" },
];

const STORAGE_KEY = "megacook.appearance.v1";

type Listener = (settings: AppearanceSettings) => void;
const listeners = new Set<Listener>();

function clamp(n: number, min: number, max: number): number {
  return Math.min(max, Math.max(min, Math.round(n)));
}

function normalize(raw: unknown): AppearanceSettings {
  if (!raw || typeof raw !== "object") return { ...DEFAULT_APPEARANCE };
  const obj = raw as Partial<AppearanceSettings>;

  const fontSize =
    typeof obj.fontSize === "number" && Number.isFinite(obj.fontSize)
      ? clamp(obj.fontSize, FONT_SIZE_MIN, FONT_SIZE_MAX)
      : DEFAULT_APPEARANCE.fontSize;

  const codeFontSize =
    typeof obj.codeFontSize === "number" && Number.isFinite(obj.codeFontSize)
      ? clamp(obj.codeFontSize, CODE_FONT_SIZE_MIN, CODE_FONT_SIZE_MAX)
      : DEFAULT_APPEARANCE.codeFontSize;

  const theme: ThemePreset = THEME_OPTIONS.some((t) => t.id === obj.theme)
    ? (obj.theme as ThemePreset)
    : DEFAULT_APPEARANCE.theme;

  const accent: AccentPreset = ACCENT_OPTIONS.some((a) => a.id === obj.accent)
    ? (obj.accent as AccentPreset)
    : DEFAULT_APPEARANCE.accent;

  const fontFamily: FontFamilyPreset = FONT_FAMILY_OPTIONS.some(
    (f) => f.id === obj.fontFamily,
  )
    ? (obj.fontFamily as FontFamilyPreset)
    : DEFAULT_APPEARANCE.fontFamily;

  const reduceMotion =
    typeof obj.reduceMotion === "boolean"
      ? obj.reduceMotion
      : DEFAULT_APPEARANCE.reduceMotion;

  return { fontSize, codeFontSize, theme, accent, fontFamily, reduceMotion };
}

let currentSettings: AppearanceSettings = loadFromStorage();

function loadFromStorage(): AppearanceSettings {
  try {
    const raw = window.localStorage.getItem(STORAGE_KEY);
    if (!raw) return { ...DEFAULT_APPEARANCE };
    return normalize(JSON.parse(raw));
  } catch {
    return { ...DEFAULT_APPEARANCE };
  }
}

export function applyAppearance(settings: AppearanceSettings): void {
  const root = document.documentElement;
  root.style.fontSize = `${settings.fontSize}px`;
  root.style.setProperty("--mc-code-font-size", `${settings.codeFontSize}px`);
  root.dataset.theme = settings.theme;
  root.dataset.accent = settings.accent;
  root.dataset.font = settings.fontFamily;
  root.dataset.reduceMotion = settings.reduceMotion ? "true" : "false";
  root.classList.toggle("dark", settings.theme !== "daylight");
}

export function getAppearance(): AppearanceSettings {
  return currentSettings;
}

export function updateAppearance(
  patch: Partial<AppearanceSettings>,
): AppearanceSettings {
  currentSettings = normalize({ ...currentSettings, ...patch });
  applyAppearance(currentSettings);
  try {
    window.localStorage.setItem(STORAGE_KEY, JSON.stringify(currentSettings));
  } catch {
    // ignore storage quota errors
  }
  listeners.forEach((fn) => fn(currentSettings));
  return currentSettings;
}

export function resetAppearance(): AppearanceSettings {
  return updateAppearance({ ...DEFAULT_APPEARANCE });
}

export function subscribeAppearance(listener: Listener): () => void {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

let shortcutsBound = false;

/**
 * Call once at startup before React mounts: applies saved appearance immediately
 * (preventing layout flash) and binds Ctrl+ / Ctrl- / Ctrl+0 font scaling shortcuts.
 */
export function initAppearance(): void {
  currentSettings = loadFromStorage();
  applyAppearance(currentSettings);

  if (shortcutsBound) return;
  shortcutsBound = true;

  window.addEventListener("keydown", (e) => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey) return;
    if (e.key === "=" || e.key === "+") {
      e.preventDefault();
      updateAppearance({ fontSize: currentSettings.fontSize + 1 });
    } else if (e.key === "-") {
      e.preventDefault();
      updateAppearance({ fontSize: currentSettings.fontSize - 1 });
    } else if (e.key === "0") {
      e.preventDefault();
      updateAppearance({ fontSize: DEFAULT_APPEARANCE.fontSize });
    }
  });
}
