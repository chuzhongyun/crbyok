import { afterEach, expect, test, vi } from "vitest";
import { browserName } from "../src/screens/browserName";

afterEach(() => { vi.unstubAllGlobals(); });

test.each([
  ["Macintosh Safari/605", 0, "Safari · macOS"],
  ["Macintosh Safari/605", 5, "Safari · iPad"],
  ["iPhone CriOS/120 Safari/605", 5, "Chrome · iPhone"],
  ["Linux Android Chrome/130 EdgA/130", 5, "Edge · Android"],
  ["Windows Firefox/128", 0, "Firefox · Windows"],
])("uses browser and platform for %s with %i touch points", (userAgent, maxTouchPoints, expected) => {
  vi.stubGlobal("navigator", { userAgent, maxTouchPoints });
  expect(browserName()).toBe(expected);
});
