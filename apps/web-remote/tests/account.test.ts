import { test, expect } from "vitest";
import { authorization, encode } from "../src/connection/protocol";
const auth = {
  protocol: 2,
  kind: "connected",
  policy: 1,
  grant: { roots: ["work"], review: false, messages: false, approvals: false },
};
test("old, malformed or stale permissions cannot authorize a computer", () => {
  expect(authorization(encode(auth), 1).messages).toBe(false);
  for (const bad of [
    { kind: "paired" },
    { kind: "authorized" },
    { policy: 2 },
    { policy: 0 },
    { protocol: 1 },
    { grant: {} },
    { grant: { ...auth.grant, roots: [] } },
    { grant: { ...auth.grant, review: "false" } },
  ])
    expect(() => authorization(encode({ ...auth, ...bad }), 1)).toThrow();
});
test("legacy fragment never establishes trust", async () => {
  const source = await import("node:fs");
  const main = source.readFileSync("src/main.tsx", "utf8");
  expect(main).toContain("history.replaceState");
  expect(main).not.toMatch(/readInvite|new URLSearchParams/);
});
