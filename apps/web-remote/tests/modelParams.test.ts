import { test, expect } from "vitest";
import { resolveModel } from "@crbyok/remote-ui";
import { sendParams } from "../src/session/operations";
import { blank } from "../src/session/drafts";
const choice = { value: "200k", label: "200K" };
const m = {
  id: "m",
  label: "Example",
  group: "group",
  clients: ["cursor"],
  reasoning_levels: [],
  default_context: "200k",
  context_options: [choice],
};
const draft = { ...blank(), operation: "op", text: "test" };
test("inheritance displays the desktop variant but omits overrides on the wire", () => {
  const current = resolveModel(
    [m],
    "cursor",
    { model_id: "m", model_params: { context: "200k" } },
    "",
    {},
  );
  expect(current.options).toEqual({ context: "200k" });
  const v = sendParams(draft, [m], "w", 1, null);
  expect(v.model).toBeUndefined();
  expect(v.model_params).toBeUndefined();
});
test("model default is selected, hidden models fail closed and unsupported options cannot leak across models", () => {
  const selected = {
    ...draft,
    model: "m",
    params: { fast: true, effort: "high" },
  };
  expect(sendParams(selected, [m], "w", 1, null).model_params).toEqual({
    context: "200k",
  });
  expect(() =>
    sendParams(selected, [{ ...m, clients: ["other"] }], "w", 1, null),
  ).toThrow();
});

test("an explicit Fast off is distinct from omission and lost options block submit", () => {
  const selected = { ...draft, model: "m", params: { fast: false } };
  const available = [{ ...m, supports_fast: true }];
  expect(sendParams(selected, available, "w", 1, null).model_params?.fast).toBe(
    false,
  );
  expect(
    sendParams({ ...selected, params: {} }, available, "w", 1, null)
      .model_params?.fast,
  ).toBeUndefined();
  expect(() =>
    sendParams(
      { ...selected, params: { context: "removed" } },
      available,
      "w",
      1,
      null,
    ),
  ).toThrow();
});
