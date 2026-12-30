import { expect, test } from "vitest";
import type { LinkFileChange, SessionView } from "@crbyok/remote-ui";
import { reviewAllowed } from "../src/session/permissions";
const f: LinkFileChange = {
  path: "a",
  kind: "modified",
  revision: "preview",
  restorable: true,
  kept_base: false,
  matches_cursor: true,
  added_lines: 2,
  removed_lines: 1,
  diff: "",
};
const grant = {
  roots: ["root"],
  review: true,
  approvals: false,
  messages: false,
};
function allowed(file: LinkFileChange, undo: boolean, tasks = 0) {
  const view = {
    hydrated: true,
    state: "idle",
    pending_interactions: [],
    file_changes: [file],
  } as unknown as SessionView;
  return reviewAllowed(grant, view, tasks, [file], undo);
}
test("unknown original can be kept, never deleted; missing disk revision or active work disables review", () => {
  expect(allowed({ ...f, restorable: false }, false)).toBe(true);
  expect(allowed({ ...f, restorable: false }, true)).toBe(false);
  expect(allowed({ ...f, kind: "added", matches_cursor: false }, true)).toBe(
    false,
  );
  expect(allowed({ ...f, kind: "added" }, true)).toBe(true);
  for (const undo of [false, true]) {
    expect(allowed({ ...f, revision: "" }, undo)).toBe(false);
    expect(allowed(f, undo, 1)).toBe(false);
  }
});

test("truncated differences cannot be undone blind", () => {
  expect(allowed({ ...f, diff: "text…(truncated)" }, true)).toBe(false);
});
