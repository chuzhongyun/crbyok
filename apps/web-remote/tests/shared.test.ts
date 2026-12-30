import { expect, test } from "vitest";
import { canKeep, canUndo, resolveModel, LINK_PROTOCOL_VERSION } from "@crbyok/remote-ui";

test("the browser consumes common model and file review rules without a native bridge", () => {
  expect(LINK_PROTOCOL_VERSION).toBe(2);
  const file = { revision: "disk", restorable: false, kept_base: false, matches_cursor: false,
    path: "index.html", kind: "added", added_lines: 1, removed_lines: 0, diff: "" };
  expect(canKeep([file])).toBe(true);
  expect(canUndo([file])).toBe(false);
  expect(resolveModel([], "cursor", null, "", {}).selected).toBeUndefined();
});
