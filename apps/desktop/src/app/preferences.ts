import { useSyncExternalStore } from "react";
import { applyTheme, isThemeId, watchSystemTheme, type ThemeId } from "../design/theme";

/**
 * Small local preferences: appearance, interface, update, and developer modes.
 *
 * Everything that comes from the backend lives in TanStack Query; this module
 * only holds choices the user makes locally, so it is deliberately a plain
 * external store instead of a global application state container.
 */
export type InterfaceMode = "simple" | "expert";
export type UpdateMode = "auto" | "manual" | "off";
export type AccountDisplayMode = "partial" | "full" | "blur";
export type CursorDisplayNameMode = "cursor" | "grok_build" | "both";

export function formatCursorDisplayName(mode: CursorDisplayNameMode): string {
  if (mode === "grok_build") return "Grok Build";
  if (mode === "both") return "Cursor / Grok Build";
  return "Cursor";
}

export function formatCursorShortDisplayName(mode: CursorDisplayNameMode): string {
  return mode === "grok_build" ? "Grok Build" : "Cursor";
}

type Preferences = {
  theme: ThemeId;
  mode: InterfaceMode;
  updateMode: UpdateMode;
  accountDisplayMode: AccountDisplayMode;
  cursorDisplayNameMode: CursorDisplayNameMode;
  developerMode: boolean;
};

const THEME_KEY = "crbyok.theme";
const MODE_KEY = "crbyok.interface-mode";
const UPDATE_MODE_KEY = "crbyok.update-mode";
const ACCOUNT_DISPLAY_MODE_KEY = "crbyok.account-display-mode";
const CURSOR_DISPLAY_NAME_KEY = "crbyok.cursor-display-name";
const DEVELOPER_MODE_KEY = "crbyok.developer-mode";

function savedTheme(): ThemeId {
  try {
    const saved = localStorage.getItem(THEME_KEY);
    return isThemeId(saved) ? saved : "system";
  } catch {
    return "system";
  }
}

function savedMode(): InterfaceMode {
  try {
    return localStorage.getItem(MODE_KEY) === "expert" ? "expert" : "simple";
  } catch {
    return "simple";
  }
}

function savedUpdateMode(): UpdateMode {
  try {
    const saved = localStorage.getItem(UPDATE_MODE_KEY);
    return saved === "manual" || saved === "off" ? saved : "auto";
  } catch {
    return "auto";
  }
}

function savedAccountDisplayMode(): AccountDisplayMode {
  try {
    const saved = localStorage.getItem(ACCOUNT_DISPLAY_MODE_KEY);
    return saved === "full" || saved === "blur" ? saved : "partial";
  } catch {
    return "partial";
  }
}

function savedCursorDisplayNameMode(): CursorDisplayNameMode {
  try {
    const saved = localStorage.getItem(CURSOR_DISPLAY_NAME_KEY);
    return saved === "grok_build" || saved === "both" ? saved : "cursor";
  } catch {
    return "cursor";
  }
}

function savedDeveloperMode(): boolean {
  try {
    return localStorage.getItem(DEVELOPER_MODE_KEY) === "true";
  } catch {
    return false;
  }
}

let snapshot: Preferences = {
  theme: savedTheme(),
  mode: savedMode(),
  updateMode: savedUpdateMode(),
  accountDisplayMode: savedAccountDisplayMode(),
  cursorDisplayNameMode: savedCursorDisplayNameMode(),
  developerMode: savedDeveloperMode(),
};
const listeners = new Set<() => void>();
let stopSystemThemeWatch: (() => void) | null = null;

function syncSystemThemeWatcher(theme: ThemeId) {
  if (theme === "system") {
    if (!stopSystemThemeWatch) {
      stopSystemThemeWatch = watchSystemTheme(() => {
        if (snapshot.theme === "system") {
          applyTheme("system");
        }
      });
    }
    return;
  }
  stopSystemThemeWatch?.();
  stopSystemThemeWatch = null;
}

syncSystemThemeWatcher(snapshot.theme);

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
    syncSystemThemeWatcher(theme);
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
  setUpdateMode(updateMode: UpdateMode) {
    try {
      localStorage.setItem(UPDATE_MODE_KEY, updateMode);
    } catch {
      // Same as above.
    }
    update({ updateMode });
  },
  setAccountDisplayMode(accountDisplayMode: AccountDisplayMode) {
    try {
      localStorage.setItem(ACCOUNT_DISPLAY_MODE_KEY, accountDisplayMode);
    } catch {
      // Same as above.
    }
    update({ accountDisplayMode });
  },
  setCursorDisplayNameMode(cursorDisplayNameMode: CursorDisplayNameMode) {
    try {
      localStorage.setItem(CURSOR_DISPLAY_NAME_KEY, cursorDisplayNameMode);
    } catch {
      // Same as above.
    }
    update({ cursorDisplayNameMode });
  },
  setDeveloperMode(developerMode: boolean) {
    try {
      localStorage.setItem(DEVELOPER_MODE_KEY, String(developerMode));
    } catch {
      // The choice still applies for this session.
    }
    update({ developerMode });
  },
};

export function usePreferences() {
  return useSyncExternalStore(preferences.subscribe, preferences.getSnapshot);
}

export function useInterfaceMode(): InterfaceMode {
  return usePreferences().mode;
}

export function useUpdateMode(): UpdateMode {
  return usePreferences().updateMode;
}

export function useAccountDisplayMode(): AccountDisplayMode {
  return usePreferences().accountDisplayMode;
}

export function useCursorDisplayNameMode(): CursorDisplayNameMode {
  return usePreferences().cursorDisplayNameMode;
}

export function useCursorDisplayName(): string {
  return formatCursorDisplayName(useCursorDisplayNameMode());
}
