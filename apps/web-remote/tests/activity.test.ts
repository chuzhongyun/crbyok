import { interactionKey } from "../src/session/activity";
import { test, expect } from "vitest";
import type { LinkSessionSummary } from "@crbyok/remote-ui";
import { sessions, activity, eventKey, changes } from "../src/session/activity";
const a = {
  session_id: "a",
  client: "cursor",
  title: "same",
  workspace_path: "/a",
  workspace_paths: ["/a", "/b"],
  pending_approvals: 0,
  state: "idle",
  hydrated: true,
  updated_at_ms: 5,
} satisfies LinkSessionSummary;
test("multi-root rows count once and pinned order stays deterministic", () => {
  const b = {
    ...a,
    session_id: "b",
    workspace_paths: ["/a"],
    pinned: true,
    updated_at_ms: 1,
  };
  const data = [a, b, { ...a, client: "other", session_id: "c" }, a];
  expect(sessions(data)).toEqual([b, a]);
  expect(sessions(data, "/b")).toEqual([a]);
  expect(sessions(data, "/lost")).toEqual([]);
});
test("replaying a completed snapshot never creates another unread event", () => {
  const done = { ...a, completed_turn_id: "turn1", last_outcome: "completed" };
  expect(changes(new Map(), [done], new Set()).size).toBe(0);
  const before = new Map([["a", eventKey(a)]]);
  expect(changes(before, [done], new Set())).toEqual(new Set(["a"]));
  before.set("a", eventKey(done));
  expect(changes(before, [done], new Set()).size).toBe(0);
  expect(
    changes(before, [{ ...done, completed_turn_id: "turn2" }], new Set()),
  ).toEqual(new Set(["a"]));
  expect(activity({ ...done, pending_approvals: 1 })).toBe("pending");
  expect(changes(before, [], new Set(["a"])).size).toBe(0);
});

test("approval replacement with the same count differs, while reordered frames do not", () => {
  const a = { turn_id: "turn", interaction_id: "a" };
  const b = { ...a, interaction_id: "b" };
  expect(interactionKey([a, b])).toBe(interactionKey([b, a]));
  expect(interactionKey([a])).not.toBe(interactionKey([b]));
  expect(interactionKey([a])).not.toBe(
    interactionKey([{ ...a, turn_id: "next" }]),
  );
});
