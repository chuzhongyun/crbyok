import { afterEach, describe, expect, it } from "vitest";
import type { CallSummary, PluginDescriptor, Provider, RoutingGroup } from "../../src/api/generated";
import { defaults, localKey } from "../../src/app/experience";
import {
  initialSetup,
  recommendations,
  rememberSetup,
  resumeSetup,
  skip,
} from "../../src/features/onboarding/progress";
import { actualCalls, groupCalls } from "../../src/features/calls/grouping";
import { candidates, decision, settings } from "../../src/features/models/discovery";
import { historyRows, safeProvider, retained, purge, type Entry } from "../../src/features/history/journal";
import { groupChanges } from "../../src/features/history/recover";

afterEach(() => {
  localStorage.clear();
});
describe("setup and recovery", () => {
  it("persists a resumable selection without URL secrets", () => {
    const url = "https://user:secret@api.example.com/private/secret?token=secret";
    rememberSetup({ ...initialSetup, url, clients: ["cursor", "claude_desktop"], step: 2 });
    expect(localStorage.getItem(localKey("setup"))).not.toContain("secret");
    expect(resumeSetup()).toMatchObject({
      clients: ["cursor", "claude_desktop"],
      step: 2,
      url: "https://api.example.com",
    });
    skip();
    expect(resumeSetup()).toBeNull();
  });
  it("leaves uncertain recommendations empty, excludes other capabilities", () => {
    expect(recommendations(["vision-test", "gpt-image-1", "audio-mini"], "balanced")).toEqual([]);
    expect(recommendations(["flash-1", "flash-2", "mini", "audio-mini"], "speed")).toEqual(["flash-1", "mini"]);
  });
  it("never archives credentials or advanced payloads", () => {
    const p = {
      name: "test",
      base_url: "https://user:secret@example.com/private?key=secret",
      custom_headers: { Authorization: "secret" },
      openai_extra_params: { token: "secret" },
      enabled: true,
      models: [{ model_id: "test", tooltip_data: "secret" }],
    } as unknown as Provider;
    const safe = safeProvider(p);
    expect(JSON.stringify(safe)).not.toContain("secret");
    expect(safe).toMatchObject({
      enabled: false,
      base_url: "https://example.com",
      models: [{ model_id: "test" }],
    });
  });
  it("protects later edits and detects conflicting fields", () => {
    const before = { name: "x", policy: { concurrency: 1 }, enabled: false } as RoutingGroup;
    const after = { ...before, policy: { concurrency: 3 } };
    const current = { ...after, name: "later", policy: { concurrency: 4, note: "private" } };
    const diff = groupChanges(before, after, current);
    expect(diff.conflicts).toEqual(["concurrency"]);
    expect(diff.result).toMatchObject({ name: "later", policy: { concurrency: 1, note: "private" } });
  });
  it("expires only the recovery data and purges related copies with deleted groups", () => {
    const g = { id: "g" } as RoutingGroup;
    const entries: Entry[] = [
      { id: "a", time: 1, title: "edit", trash: false, change: { kind: "group", before: g, after: g } },
      { id: "b", time: 1, title: "delete", trash: true, change: { kind: "deleted-group", value: g } },
    ];
    const summaries = entries.map((e) => ({ ...e, change: undefined, trash: false }));
    expect(retained(entries, 31 * 86400000, defaults)).toEqual(summaries);
    expect(purge(entries, ["b"])).toEqual(summaries);
    expect(purge(summaries, ["b"])).toEqual([summaries[0]]);
    expect(entries[0].change).toBeDefined();
  });
  it("shows deletions once in history and keeps the recycle bin lifetime independent", () => {
    const entries: Entry[] = [
      { id: "a", time: 0, title: "edit", trash: false },
      { id: "b", time: 0, title: "delete", trash: true, change: { kind: "deleted-models", provider: "p", models: [] } },
    ];
    const day = 86400000;
    expect(historyRows(entries, false, day, defaults)).toEqual(entries);
    expect(historyRows(entries, true, day, defaults)).toEqual([entries[1]]);
    const afterMonth = retained(entries, 30 * day, defaults);
    expect(historyRows(afterMonth, true, 30 * day, defaults)).toEqual([]);
    expect(historyRows(afterMonth, false, 30 * day, defaults)).toHaveLength(2);
    expect(afterMonth[1].change).toBeUndefined();
    expect(retained(afterMonth, 90 * day, defaults)).toEqual([]);
    const longTrash = { ...defaults, keepTrash: 0 };
    const afterExpiry = retained(entries, 91 * day, longTrash);
    expect(historyRows(afterExpiry, false, 91 * day, longTrash)).toEqual([]);
    expect(historyRows(afterExpiry, true, 91 * day, longTrash)).toEqual([entries[1]]);
  });
});
describe("model discovery", () => {
  it("protects configured models and separates disabled plugin models", () => {
    const p = {
      id: "p",
      name: "P",
      models: [{ model_id: "one" }],
      discovered_models: ["one", "two", "two"],
    } as Provider;
    const plugin = {
      id: "plug",
      name: "Plugin",
      providers: [{ id: "channel", models: [{ modelId: "two", enabled: false }] }],
    } as PluginDescriptor;
    const rows = candidates([p], [plugin]);
    expect(rows).toHaveLength(2);
    expect(rows[0].key).not.toBe(rows[1].key);
    expect(decision(rows[1], settings(), 0)).toBe("disabled");
    plugin.providers[0].models[0].pending = true;
    expect(candidates([], [{ ...plugin, enabled: false }])).toEqual([]);
    const pending = candidates([], [plugin])[0];
    const rule = settings();
    expect(decision(pending, rule, 0)).toBe("new");
    rule.modes[pending.source] = "auto";
    expect(decision(pending, rule, 0)).toBe("auto");
    expect(decision(rows[1], rule, 0)).toBe("disabled");
  });
  it("pauses automatic additions on rule conflicts and honors explicit exceptions", () => {
    const x = { key: "key", name: "test-1", label: "P", source: "p" };
    const rules = settings();
    rules.modes.p = "auto";
    rules.rules.push({ id: "r", match: "prefix", text: "test", until: 50 });
    expect(decision(x, rules, 40)).toBe("conflict");
    expect(decision(x, rules, 51)).toBe("auto");
    rules.ignored.key = 0;
    expect(decision(x, rules, 40)).toBe("ignored");
    delete rules.ignored.key;
    rules.allow.key = ["r"];
    expect(decision(x, rules, 40)).toBe("auto");
  });
});
describe("call grouping", () => {
  it("keeps distinct clients separate, folds attempts and removes overlapping page rows", () => {
    const call = (call_id: string, request_id: string) =>
      ({ call_id, run_id: "r", conversation_id: "c", routing: { request_id } }) as CallSummary;
    const rows = [call("1", "a"), call("1", "a"), call("2", "a"), call("3", "b"), call("harness:codex:4", "b")];
    expect(groupCalls(rows, "request").map((x) => x.length)).toEqual([3, 1]);
    expect(groupCalls(rows, "round").map((x) => x.length)).toEqual([2, 1, 1]);
    expect(groupCalls(rows, "attempt")).toHaveLength(4);
    expect(
      actualCalls([call("model-test-exclude", "a"), { ...rows[0], routing: { ...rows[0].routing!, test: true } }]),
    ).toHaveLength(0);
  });
  it("does not infer conversations by proximity", () => {
    const calls = [{ call_id: "a" }, { call_id: "b" }] as CallSummary[];
    expect(groupCalls(calls, "request")).toHaveLength(2);
    expect(groupCalls(calls, "session")).toHaveLength(2);
  });
});
