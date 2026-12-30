import { expect, test } from "vitest";
import type { LinkPendingInteraction, SessionView } from "@crbyok/remote-ui";
import { canAnswer } from "../src/session/permissions";
const p: LinkPendingInteraction = {
  turn_id: "a",
  interaction_id: "id",
  kind: "exec_read",
  title: "",
  detail: "",
  questions: [],
};
const view = {
  hydrated: true,
  state: "awaiting_input",
  active_turn_id: "a",
  pending_interactions: [p],
} as SessionView;
const grant = {
  messages: false,
  approvals: true,
  review: false,
  roots: ["work"],
};
test("answers require independent approval permission and the exact active question", () => {
  expect(canAnswer(grant, view, p)).toBe(true);
  expect(canAnswer({ ...grant, approvals: false }, view, p)).toBe(false);
  expect(canAnswer(grant, { ...view, hydrated: false }, p)).toBe(false);
  for (const changes of [
    { turn_id: "stale" },
    { interaction_id: "old" },
    { kind: "desktop" },
  ])
    expect(canAnswer(grant, view, { ...p, ...changes })).toBe(false);
});
