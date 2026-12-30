import { beforeEach, describe, expect, it, vi } from "vitest";
import { maskAccountDisplay, maskAccountText } from "../../src/ui/accountMask";

type PreferencesModule = typeof import("../../src/app/preferences");

let module: PreferencesModule;

beforeEach(async () => {
  vi.resetModules();
  localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  module = await import("../../src/app/preferences");
});

describe("preferences", () => {
  it("starts with system theme, simple interface, auto updates, and partial account masking", () => {
    expect(module.preferences.getSnapshot()).toEqual({
      theme: "system",
      mode: "simple",
      updateMode: "auto",
      accountDisplayMode: "partial",
      cursorDisplayNameMode: "cursor",
      developerMode: false,
    });
  });

  it("persists and applies a theme change", () => {
    const listener = vi.fn();
    const unsubscribe = module.preferences.subscribe(listener);

    module.preferences.setTheme("default-light");

    expect(module.preferences.getSnapshot().theme).toBe("default-light");
    expect(localStorage.getItem("crbyok.theme")).toBe("default-light");
    expect(document.documentElement.dataset.theme).toBe("default-light");
    expect(listener).toHaveBeenCalledTimes(1);

    unsubscribe();
    module.preferences.setTheme("default-dark");
    expect(listener).toHaveBeenCalledTimes(1);
  });

  it("follows system color scheme changes when theme is set to system", async () => {
    let matchesLight = true;
    const changeListeners = new Set<() => void>();
    vi.stubGlobal("matchMedia", vi.fn(() => ({
      get matches() {
        return matchesLight;
      },
      addEventListener: (_event: string, listener: () => void) => {
        changeListeners.add(listener);
      },
      removeEventListener: (_event: string, listener: () => void) => {
        changeListeners.delete(listener);
      },
    })));
    vi.resetModules();

    const fresh = await import("../../src/app/preferences");
    const themeModule = await import("../../src/design/theme");

    expect(fresh.preferences.getSnapshot().theme).toBe("system");
    expect(themeModule.applyTheme("system")).toBe("default-light");
    expect(document.documentElement.dataset.theme).toBe("default-light");

    matchesLight = false;
    changeListeners.forEach((listener) => listener());
    expect(document.documentElement.dataset.theme).toBe("default-dark");

    fresh.preferences.setTheme("default-light");
    expect(changeListeners.size).toBe(0);
    expect(document.documentElement.dataset.theme).toBe("default-light");

    vi.unstubAllGlobals();
  });

  it("persists the expert interface mode without touching other fields", () => {
    module.preferences.setMode("expert");

    expect(module.preferences.getSnapshot()).toEqual({
      theme: "system",
      mode: "expert",
      updateMode: "auto",
      accountDisplayMode: "partial",
      cursorDisplayNameMode: "cursor",
      developerMode: false,
    });
    expect(localStorage.getItem("crbyok.interface-mode")).toBe("expert");
  });

  it("persists update mode choices", () => {
    module.preferences.setUpdateMode("manual");
    expect(module.preferences.getSnapshot().updateMode).toBe("manual");
    expect(localStorage.getItem("crbyok.update-mode")).toBe("manual");

    module.preferences.setUpdateMode("off");
    expect(module.preferences.getSnapshot().updateMode).toBe("off");
    expect(localStorage.getItem("crbyok.update-mode")).toBe("off");
  });

  it("persists plugin account display mode choices", () => {
    module.preferences.setAccountDisplayMode("full");
    expect(module.preferences.getSnapshot().accountDisplayMode).toBe("full");
    expect(localStorage.getItem("crbyok.account-display-mode")).toBe("full");

    module.preferences.setAccountDisplayMode("blur");
    expect(module.preferences.getSnapshot().accountDisplayMode).toBe("blur");
    expect(localStorage.getItem("crbyok.account-display-mode")).toBe("blur");
  });

  it("persists Cursor display name easter-egg choices and formats labels", () => {
    expect(module.formatCursorDisplayName("cursor")).toBe("Cursor");
    expect(module.formatCursorDisplayName("grok_build")).toBe("Grok Build");

    module.preferences.setCursorDisplayNameMode("grok_build");
    expect(module.preferences.getSnapshot().cursorDisplayNameMode).toBe("grok_build");
    expect(localStorage.getItem("crbyok.cursor-display-name")).toBe("grok_build");

    module.preferences.setCursorDisplayNameMode("cursor");
    expect(module.preferences.getSnapshot().cursorDisplayNameMode).toBe("cursor");
    expect(localStorage.getItem("crbyok.cursor-display-name")).toBe("cursor");
  });

  it("persists developer mode choices", () => {
    module.preferences.setDeveloperMode(true);
    expect(module.preferences.getSnapshot().developerMode).toBe(true);
    expect(localStorage.getItem("crbyok.developer-mode")).toBe("true");

    module.preferences.setDeveloperMode(false);
    expect(module.preferences.getSnapshot().developerMode).toBe(false);
    expect(localStorage.getItem("crbyok.developer-mode")).toBe("false");
  });

  it("restores saved choices on the next module load", async () => {
    localStorage.setItem("crbyok.theme", "default-light");
    localStorage.setItem("crbyok.interface-mode", "expert");
    localStorage.setItem("crbyok.update-mode", "manual");
    localStorage.setItem("crbyok.account-display-mode", "blur");
    localStorage.setItem("crbyok.cursor-display-name", "grok_build");
    localStorage.setItem("crbyok.developer-mode", "true");
    vi.resetModules();

    const restored = await import("../../src/app/preferences");

    expect(restored.preferences.getSnapshot()).toEqual({
      theme: "default-light",
      mode: "expert",
      updateMode: "manual",
      accountDisplayMode: "blur",
      cursorDisplayNameMode: "grok_build",
      developerMode: true,
    });
  });

  it("normalizes unknown saved cursor display name values back to cursor", async () => {
    localStorage.setItem("crbyok.cursor-display-name", "both");
    vi.resetModules();

    const restored = await import("../../src/app/preferences");

    expect(restored.preferences.getSnapshot().cursorDisplayNameMode).toBe("cursor");
  });
});

describe("accountMask", () => {
  it("masks emails and IDs in partial mode without double-masking upstream values", () => {
    expect(maskAccountDisplay("alice@gmail.com", "partial")).toBe("al***@g***.com");
    expect(maskAccountDisplay("13812346546", "partial")).toBe("*******6546");
    expect(maskAccountDisplay("*******6546", "partial")).toBe("*******6546");
  });

  it("returns raw display names in full mode and neutral bullets in blur mode", () => {
    expect(maskAccountDisplay("alice@gmail.com", "full")).toBe("alice@gmail.com");
    expect(maskAccountDisplay("*******6546", "blur")).toBe("•••••••••••");
    expect(maskAccountDisplay("abc", "blur")).toBe("••••••");
  });

  it("only masks embedded emails in descriptions while keeping plan labels readable", () => {
    expect(maskAccountText("体验版", "partial")).toBe("体验版");
    expect(maskAccountText("体验版", "blur")).toBe("体验版");
    expect(maskAccountText("Google AI Pro · alice@gmail.com", "partial")).toBe("Google AI Pro · al***@g***.com");
    expect(maskAccountText("Google AI Pro · alice@gmail.com", "blur")).toBe("Google AI Pro · ••••••••••••");
    expect(maskAccountText("Google AI Pro · alice@gmail.com", "full")).toBe("Google AI Pro · alice@gmail.com");
  });
});
