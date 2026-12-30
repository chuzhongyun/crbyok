export type ThemeMode = "system" | "light" | "dark";
export type LanguageMode = "system" | "zh" | "en";
export type FontScale = 0.9 | 1 | 1.15 | 1.3;
export type ChatSurface = "agent" | "ide";

export interface MobilePreferences {
  phoneName: string;
  theme: ThemeMode;
  language: LanguageMode;
  fontScale: FontScale;
  speechEnabled: boolean;
  speechRate: number;
  speechVoiceUri: string;
  lastComputerId: string | null;
  selectedClientByComputer: Record<string, string>;
  chatSurface: ChatSurface;
  autoKeepChanges: boolean;
}

const PREFS_KEY = "crbyok.mobile.prefs.v2";
let localName = typeof navigator !== "undefined" && /Android/.test(navigator.userAgent) ? "Android" : "iPhone";
export function setLocalName(name: string) {
  if (name.trim()) localName = name.trim();
}
export function localDeviceName() { return localName; }

export function defaultPreferences(): MobilePreferences {
  return {
    phoneName: localDeviceName(),
    theme: "system",
    language: "system",
    fontScale: 1,
    speechEnabled: false,
    speechRate: 1.0,
    speechVoiceUri: "",
    lastComputerId: null,
    selectedClientByComputer: {},
    chatSurface: "agent",
    autoKeepChanges: false,
  };
}

export function loadPreferences(): MobilePreferences {
  const base = defaultPreferences();
  try {
    const raw = localStorage.getItem(PREFS_KEY);
    if (!raw) return base;
    const parsed = JSON.parse(raw) as Partial<MobilePreferences>;
    return {
      phoneName:
        typeof parsed.phoneName === "string" && parsed.phoneName.trim() && parsed.phoneName !== "My iPhone"
          ? parsed.phoneName
          : base.phoneName,
      theme:
        parsed.theme === "light" || parsed.theme === "dark" || parsed.theme === "system"
          ? parsed.theme
          : "system",
      language:
        parsed.language === "zh" || parsed.language === "en" || parsed.language === "system"
          ? parsed.language
          : "system",
      fontScale:
        parsed.fontScale === 0.9 ||
        parsed.fontScale === 1 ||
        parsed.fontScale === 1.15 ||
        parsed.fontScale === 1.3
          ? parsed.fontScale
          : 1,
      speechEnabled: Boolean(parsed.speechEnabled),
      speechRate:
        typeof parsed.speechRate === "number" &&
        parsed.speechRate >= 0.6 &&
        parsed.speechRate <= 1.8
          ? parsed.speechRate
          : 1.0,
      speechVoiceUri: typeof parsed.speechVoiceUri === "string" ? parsed.speechVoiceUri : "",
      lastComputerId: typeof parsed.lastComputerId === "string" ? parsed.lastComputerId : null,
      selectedClientByComputer:
        parsed.selectedClientByComputer && typeof parsed.selectedClientByComputer === "object"
          ? (parsed.selectedClientByComputer as Record<string, string>)
          : {},
      chatSurface: parsed.chatSurface === "ide" ? "ide" : "agent",
      autoKeepChanges: Boolean(parsed.autoKeepChanges),
    };
  } catch {
    return base;
  }
}

export function savePreferences(prefs: MobilePreferences): void {
  try {
    localStorage.setItem(PREFS_KEY, JSON.stringify({ ...prefs, phoneName: prefs.phoneName === localDeviceName() ? "" : prefs.phoneName }));
  } catch {
    // Ignore storage quota errors in restricted webviews.
  }
}

export function resolveEffectiveTheme(mode: ThemeMode): "light" | "dark" {
  if (mode === "light" || mode === "dark") return mode;
  if (typeof window !== "undefined" && window.matchMedia?.("(prefers-color-scheme: dark)").matches) {
    return "dark";
  }
  return "light";
}

export function resolveEffectiveLanguage(mode: LanguageMode): "zh" | "en" {
  if (mode === "zh" || mode === "en") return mode;
  if (typeof navigator !== "undefined" && navigator.language.toLowerCase().startsWith("zh")) {
    return "zh";
  }
  return "en";
}
