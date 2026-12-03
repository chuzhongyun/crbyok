import { useSyncExternalStore } from "react";
import { applyTheme, isThemeId, type ThemeId } from "../design/theme";

/**
 * Small local preferences: theme and the simple/expert interface mode.
 *
 * Everything that comes from the backend lives in TanStack Query; this module
 * only holds choices the user makes about presentation, so it is deliberately
 * a plain external store instead of a global application state container.
 */
export type InterfaceMode = "simple" | "expert";

type Preferences = {
  theme: ThemeId;
  mode: InterfaceMode;
};

const THEME_KEY = "crbyok.theme";
const MODE_KEY = "crbyok.interface-mode";

function savedTheme(): ThemeId {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    return isThemeId(saved) ? saved : "default-dark";
  } catch {
    return "default-dark";
  }
}

function savedMode(): InterfaceMode {
  try {
    return localStorage.getItem(MODE_KEY) === "expert" ? "expert" : "simple";
  } catch {
    return "simple";
  }
}

let snapshot: Preferences = { theme: savedTheme(), mode: savedMode() };
const listeners = new Set<() => void>();

function update(patch: Partial<Preferences>) {
  snapshot = { ...snapshot, ...patch };
  listeners.forEach((listener) => listener());
}

export const preferences = {
  subscribe(listener: () => void) {
    listeners.add(listener);
    return () => listeners.delete(listener);
  },
  getSnapshot: () => snapshot,
  setTheme(theme: ThemeId) {
    try {
      localStorage.setItem(THEME_KEY, theme);
    } catch {
      // A locked-down WebView can reject storage; the choice still applies now.
    }
    applyTheme(theme);
    update({ theme });
  },
  setMode(mode: InterfaceMode) {
    try {
      localStorage.setItem(MODE_KEY, mode);
    } catch {
      // Same as above.
    }
    update({ mode });
  },
};

export function usePreferences() {
  return useSyncExternalStore(preferences.subscribe, preferences.getSnapshot);
}

export function useInterfaceMode(): InterfaceMode {
  return usePreferences().mode;
}
