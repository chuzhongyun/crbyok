import { test, expect } from "vitest";
import { full } from "../src/session/mirror";
test("only an explicit complete snapshot can initialize a matching serial", () => {
  const d = {
    session_id: "s",
    serial: 3,
    start: 0,
    partial: false,
    hydrated: false,
  };
  expect(full(d, "s", 3)).toBe(true);
  for (const change of [
    { serial: 2 },
    { session_id: "stale" },
    { start: 1 },
    { partial: true },
    { hydrated: undefined },
  ])
    expect(full({ ...d, ...change }, "s", 3)).toBe(false);
});
