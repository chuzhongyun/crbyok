import { test, expect, vi } from "vitest";
import { scope } from "../src/connection/account";
test("browser secret namespaces bind origin, account, version and browser", () => {
  vi.stubGlobal("location", { origin: "https://localhost" });
  const me = {
    issuer:"realm",
    account_id: "a",
    epoch: 1,
    browser_id: "b",
    root: null,
    csrf: "",
    recent: true,
  };
  const key = scope(me, "b");
  expect(scope({...me,issuer:"other"},"b")).not.toBe(key);
  expect(scope({ ...me, account_id: "aa" }, "b")).not.toBe(key);
  expect(scope({ ...me, epoch: 2 }, "b")).not.toBe(key);
  expect(scope(me, "bb")).not.toBe(key);
  vi.stubGlobal("location", { origin: "https://example.org" });
  expect(scope(me, "b")).not.toBe(key);
  vi.unstubAllGlobals();
});
