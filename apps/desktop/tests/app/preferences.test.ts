import { beforeEach, describe, expect, it, vi } from "vitest";

type PreferencesModule = typeof import("../../src/app/preferences");

let module: PreferencesModule;

beforeEach(async () => {
  vi.resetModules();
  localStorage.clear();
  document.documentElement.removeAttribute("data-theme");
  module = await import("../../src/app/preferences");
});

describe("preferences", () => {
  it("starts with the dark theme and the simple interface", () => {
    expect(module.preferences.getSnapshot()).toEqual({ theme: "default-dark", mode: "simple" });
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

  it("persists the expert interface mode without touching the theme", () => {
    module.preferences.setMode("expert");

    expect(module.preferences.getSnapshot()).toEqual({ theme: "default-dark", mode: "expert" });
    expect(localStorage.getItem("crbyok.interface-mode")).toBe("expert");
  });

  it("restores saved choices on the next module load", async () => {
    localStorage.setItem("crbyok.theme", "default-light");
    localStorage.setItem("crbyok.interface-mode", "expert");
    vi.resetModules();

    const restored = await import("../../src/app/preferences");

    expect(restored.preferences.getSnapshot()).toEqual({
      theme: "default-light",
      mode: "expert",
    });
  });
});
