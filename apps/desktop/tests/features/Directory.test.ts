import { describe, expect, it } from "vitest";
import { groupPage, objectKey } from "../../src/routes/destinations";
import { searchItems, matchItems } from "../../src/shell/searchItems";
import { modelRows } from "../../src/features/models/catalog";
import type { PluginDescriptor, Provider, RoutingGroup } from "../../src/api/generated";

const id = "组/推理 #1";
const group = {
  id,
  name: "主要",
  slug: "main",
  enabled: true,
  entries: ["cursor"],
  policy: { hide_members: true },
  members: [{ model_id: "one", enabled: true }],
} as RoutingGroup;
const provider = {
  name: "自用",
  enabled: true,
  id: "a",
  enabled_clients: ["cursor"],
  models: [
    { id: "one", model_id: "same" },
    { id: "two", model_id: "other", visible_clients: [] },
  ],
} as Provider;
const plugin = {
  id: "b",
  name: "插件来源",
  enabled: true,
  enabledClients: ["cursor"],
  providers: [
    {
      id: "service",
      resourceType: "pool",
      configured: false,
      models: [{ id: "three", modelId: "same", enabled: true }],
    },
  ],
} as PluginDescriptor;
describe("desktop directory", () => {
  it("keeps object identity across tabs and distinguishes different targets", () => {
    const url = new URL(groupPage(id, "advanced", "rate-limit"), "https://local");
    expect(url.searchParams.get("group")).toBe(id);
    const key = objectKey(url.pathname, url.search);
    url.searchParams.set("tab", "rules");
    expect(objectKey(url.pathname, url.search)).toBe(key);
    url.searchParams.set("group", "different");
    expect(objectKey(url.pathname, url.search)).not.toBe(key);
  });
  it("matches full-width, aliases and client names without losing model sources", () => {
    const items = searchItems("Cursor", [provider], [plugin], [group]);
    const search = (input: string) => matchItems(items, input, "/routing-groups");
    expect(search("个性化")[0].to).toBe("/directory");
    expect(search("操作偏好")[0].to).toBe("/directory?tab=preferences");
    expect(search(" ４２９ ")[0].to).toBe(groupPage(id, "advanced", "rate-limit"));
    for (const alias of ["生图", "压缩", "账号", "端口", "密钥", "详细模式", "证书", "提示词", "导入"])
      expect(search(alias).length).toBeGreaterThan(0);
    expect(search("SaMe").map((x) => x.to)).toEqual(["/models?model=one", "/models?model=three"]);
    expect(search("SaMe")[1].parent).toContain(plugin.name);
  });
  it("omits inactive plugin models while keeping the supplier accessible for reactivation", () => {
    const off = { ...plugin, enabled: false };
    for (const client of [undefined, "cursor"] as const) {
      expect(modelRows([provider], [off], [], client).map((row) => row.id)).toEqual(["one", "two"]);
      expect(modelRows([], [plugin], [], client).map((row) => row.id)).toEqual(["three"]);
    }
    const items = searchItems("Cursor", [provider], [off]);
    expect(matchItems(items, "same", "/").map((x) => x.to)).toEqual(["/models?model=one"]);
    expect(matchItems(items, off.name, "/")).toHaveLength(1);
  });
  it("explains hidden, parent scope and account constraints independently", () => {
    const rows = modelRows([provider], [plugin], [group], "cursor");
    expect(rows.map((m) => m.issue)).toEqual(["组内隐藏 · 主要", "模型未开放", "检查插件账号"]);
    expect(modelRows([provider], [], [], "codex")[0].issue).toBe("供应商未开放");
    expect(modelRows([provider], [], [], "cursor")[0].issue).toBe("");
  });
});
