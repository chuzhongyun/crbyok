import { afterEach, expect, it, vi } from "vitest";

afterEach(() => {
  vi.unstubAllGlobals();
  localStorage.clear();
  vi.resetModules();
});

it("keeps only safe routes and isolates profiles", async () => {
  vi.stubGlobal("__previewScope", "one");
  const { remember, preview, suppressUsagePreview } = await import("../../src/app/launchSnapshot");
  remember({ path: "/providers" });
  remember({ path: "/calls/private-id" });
  remember({ path: "/models?secret=value" });
  expect(preview.path).toBe("/providers");
  const month = [Date.now(), 2, 0, 123, -1, 123];
  remember({ month });
  vi.resetModules();
  expect((await import("../../src/app/launchSnapshot")).preview.month).toEqual(month);
  suppressUsagePreview(true);
  remember({ month });
  expect(preview.month).toBeUndefined();
  vi.resetModules();
  vi.stubGlobal("__previewScope", "two");
  expect((await import("../../src/app/launchSnapshot")).preview.path).toBeUndefined();
});

it("ignores malformed or expired usage previews", async () => {
  vi.stubGlobal("__previewScope", "one");
  for (const raw of ["{", "null", '{"month":[1,2,3,4,5]}', '{"month":[1,"private",3,4,5]}']) {
    localStorage.setItem("crbyok:preview:one", raw);
    vi.resetModules();
    expect((await import("../../src/app/launchSnapshot")).preview.month).toBeUndefined();
  }
});
