import { test, expect } from "vitest";
import { Drafts, blank, draftKey } from "../src/session/drafts";
import { lookup } from "../src/session/receipts";
import { sendParams } from "../src/session/operations";
import type { LinkSessionSummary } from "@crbyok/remote-ui";
test("drafts and pending submissions stay scoped to their computer, project and session", () => {
  const book = new Drafts(),
    key = draftKey("a", "b", null);
  book.save(key, { ...blank(), text: "pending", operation: "test" });
  for (const k of [
    draftKey("c", "b", null),
    draftKey("a", "c", null),
    draftKey("a", "b", "null"),
  ])
    expect(book.get(k)).toEqual(blank());
  expect(() =>
    sendParams(book.get(key), [], "b", 3, {
      session_id: "s",
    } as LinkSessionSummary),
  ).toThrow();
});
test("unknown receipts never invoke a second send or accept another session's receipt", async () => {
  const calls: string[] = [];
  const client = {
    request: async <T>(method: string) => {
      calls.push(method);
      return { session_id: "a", turn_id: "t" } as T;
    },
  };
  expect(await lookup(client, "operation", "b")).toBeNull();
  expect(await lookup(client, "operation", "a")).toEqual({
    session_id: "a",
    turn_id: "t",
  });
  expect(calls).toEqual(["receipt", "receipt"]);
});

test("a project change must not move a draft or file reference to another root", () => {
  const draft = {
    ...blank(),
    operation: "op",
    text: "x",
    references: [{ workspace: "/a", path: "file" }],
  };
  expect(() => sendParams(draft, [], "/b", 1, null)).toThrow();
  const session = {
    session_id: "a",
    client: "cursor",
    workspace_path: "/a",
  } as LinkSessionSummary;
  const view = {
    hydrated: true,
    session_id: "a",
    serial: 2,
  } as import("@crbyok/remote-ui").SessionView;
  expect(() =>
    sendParams({ ...draft, references: [] }, [], "/b", 1, session, view),
  ).toThrow();
  expect(() =>
    sendParams(draft, [], "/a", 1, { ...session, archived: true }, view),
  ).toThrow();
});

import { project } from "../src/session/target";
test("only first entry may select the first root", () => {
  const roots = ["/a", "/b"].map((path) => ({
    path,
    name: "same",
    clients: ["cursor"],
  }));
  expect(project(roots, "")).toBe("/a");
  expect(project(roots.reverse(), "/a")).toBe("/a");
  expect(project(roots.slice(0, 1), "/a")).toBe("");
});
test("draft budget never silently evicts a pending send and revoked routes are purged", () => {
  const book = new Drafts(1400);
  const a = book.key("a", "w", null),
    b = book.key("b", "w", null);
  expect(book.save(a, { ...blank(), text: "pending", operation: "op" })).toBe(
    true,
  );
  expect(book.save(b, { ...blank(), text: "x".repeat(1000) })).toBe(false);
  expect(book.get(a).operation).toBe("op");
  expect(book.key("a", "w", null)).toBe(a);
  book.remember("a", "w", null);
  book.retain(new Set(["b"]));
  expect(book.get(a)).toEqual(blank());
  expect(book.selection("a")).toBeUndefined();
  expect(book.key("a", "w", null)).not.toBe(a);
  book.reset();
  expect(book.dirty()).toBe(false);
});
