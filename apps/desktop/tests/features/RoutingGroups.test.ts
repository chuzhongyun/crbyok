import { describe, expect, it } from "vitest";
import { retainApprovals, reorder, selectMembers, summarize } from "../../src/features/routing-groups/routing";
import type { RouteTrace, RoutingGroup } from "../../src/api/generated";

const group: RoutingGroup = {
  name: "Coding",
  slug: "coding",
  entries: ["cursor"],
  enabled: true,
  members: ["a", "b"].map((model_id) => ({ model_id, enabled: true, destination: "confirmed" })),
};

describe("routing groups", () => {
  it("keeps approvals across toggles but invalidates expanded scope even while off", () => {
    const previous = {
      ...group,
      members: group.members.map((m) => ({ ...m, options: { accounts: ["a", "b"] } })),
    };
    const off = { ...previous, enabled: false };
    const accounts = (values: string[]) =>
      retainApprovals({ ...off, members: [{ ...off.members[0], options: { accounts: values } }] }, previous)
        .members[0].destination;
    expect(retainApprovals(off, previous)).toEqual(off);
    expect(accounts(["a"])).toBe("confirmed");
    expect(accounts(["c"])).toBe("");
    expect(accounts([])).toBe("");
    expect(retainApprovals({ ...off, entries: ["codex"] }, previous).members[0].destination).toBe("");
  });
  it("keeps priority and approval separate from picker order", () => {
    const next = selectMembers(group, ["b", "c", "a"]);
    expect(next.map((x) => x.model_id)).toEqual(["a", "b", "c"]);
    expect(next[2].destination).toBe("");
    expect(reorder(next, 2, 0).map((x) => x.model_id)).toEqual(["c", "a", "b"]);
    expect(reorder(next, -1, 2)).toBe(next);
    expect(group.members[0].destination).toBe("confirmed");
  });
  it("counts a recovered call once, excluding skips and tests", () => {
    const trace: RouteTrace = {
      request_id: "r",
      group_id: "g",
      group_name: "Coding",
      slug: "coding",
      revision: "v",
      entry: "cursor",
      test: false,
      started_at_ms: 1,
      duration_ms: 37,
      status: "completed",
      steps: ["429", "context", "completed"].map((reason, i) => ({
        reason,
        model_id: String(i),
        label: String(i),
        duration_ms: 1,
        call_id: i === 1 ? null : String(i),
      })),
    };
    const retry = { ...trace, steps: trace.steps.map((step) => ({ ...step, model_id: "plugin:p/v/m" })) };
    expect(summarize([retry])).toMatchObject({ accounts: 1, switches: 0 });
    expect(summarize([trace, { ...trace, test: true }])).toEqual({
      success: 1,
      count: 1,
      switches: 1,
      accounts: 0,
      average: 37,
    });
  });
});

import {
  draftGroup,
  matchesPattern,
  slugFor,
  suggestions,
  sharedModel,
  withMembers,
} from "../../src/features/routing-groups/routing";
import { recipe, readRecipe, suggest } from "../../src/features/routing-groups/sharing";
import type { ModelChoice } from "../../src/features/routing-groups/catalog";
const options: ModelChoice[] = ["a", "b"].map((value) => ({
  value,
  label: "Same",
  provider: value,
  model: "gpt-5",
  group: value.toUpperCase(),
  accounts: [],
  entries: ["cursor"],
}));
describe("Magpie group interactions", () => {
  it("generates a unique call ID even for Chinese and duplicated names", () => {
    const g = draftGroup("日常编程", [], ["a", "b"]);
    expect(g).toMatchObject({
      enabled: true,
      strategy: "quota",
      policy: { affinity: "auto", rules: [] },
      slug: "group",
    });
    expect(slugFor("对话", [g, { slug: "group-2" }])).toBe("group-3");
    expect(slugFor("对话", [g])).toBe("group-2");
    expect(slugFor(" Coding ", [group])).toBe("coding-2");
    expect(slugFor("A".repeat(100), []).length).toBeLessThanOrEqual(64);
  });
  it("offers new suppliers to matching groups separately without changing them", () => {
    expect(sharedModel(group, [{ id: "a" }, { id: "b" }, { id: "new" }])).toBe(true);
    expect(sharedModel(group, [{ id: "a" }, { id: "new" }])).toBe(false);
    expect(group.members).toHaveLength(2);
  });
  it("discovers cross-provider duplicates without publishing them", () => {
    const matches = options.map((o) => ({ id: o.value, model: o.model, provider: o.provider }));
    expect(suggestions(matches, [])).toHaveLength(1);
    expect(suggestions(matches, [group])).toHaveLength(0);
    expect(suggestions([matches[0], matches[0]], [])).toHaveLength(0);
    expect(matchesPattern("GPT-5.2", "gpt-*.2")).toBe(true);
    expect(matchesPattern("GPT-5.3", "gpt-*.2")).toBe(false);
    expect(matchesPattern("a", "a*a")).toBe(false);
  });
  it("removes deleted targets from rules and clears an invalid manual choice", () => {
    const g = {
      ...group,
      manual_target: "a",
      policy: { rules: [{ targets: ["a"] }, { targets: ["a", "b"], images: true }] },
    };
    expect(withMembers(g, [group.members[1]])).toMatchObject({
      manual_target: null,
      policy: { rules: [{ targets: ["b"], images: true }] },
    });
  });
  it("shares model references, not destination grants, account IDs or notes", () => {
    const original = {
      ...group,
      manual_target: "a",
      policy: { note: "private", rules: [{ images: true, targets: ["b"] }] },
      members: group.members.map((m) => ({ ...m, options: { accounts: ["private-id"] } })),
    };
    const serialized = recipe(original, options);
    expect(serialized).not.toContain("private");
    expect(serialized).not.toContain("confirmed");
    expect(JSON.parse(serialized).rules[0].targets).toEqual([1]);
    const imported = readRecipe(serialized, options, [group]);
    expect(imported.group).toMatchObject({
      enabled: false,
      slug: "coding-2",
      manual_target: "a",
      policy: { rules: [{ targets: ["b"] }] },
    });
    expect(imported.group.members.every((m) => !m.destination)).toBe(true);
    expect(readRecipe(serialized, [options[0]], []).missing).toEqual(["gpt-5"]);
  });
  it("builds local proposals and preserves the confirmed input", () => {
    const draft = suggest("gpt-5 轮流", options, [], group);
    expect(draft.strategy).toBe("rotate");
    expect(draft.members).toHaveLength(2);
    expect(group.strategy).toBeUndefined();
  });
});
