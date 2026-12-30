import { controlApi as api } from "../../api/client";
import type { RoutingGroup } from "../../api/generated";
import { readLocal, writeLocal } from "../../app/experience";
import { modelInput } from "../models/access";
import { journal, type Change } from "./journal";
export type Preview = {
  detail: string;
  conflict: boolean;
  apply: () => Promise<unknown>;
  safeApply?: () => Promise<unknown>;
};
const eq = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
function check(ok: boolean) {
  if (!ok) throw Error(t("配置已改变，请重新预览"));
}
export function groupChanges(before: RoutingGroup, after: RoutingGroup, current: RoutingGroup) {
  const diff = (a: object, b: object, c: object) => {
    const changes: Record<string, unknown> = {},
      conflicts: string[] = [];
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      if (["id", "revision", "note", "policy"].includes(k) || eq(Reflect.get(a, k), Reflect.get(b, k))) continue;
      if (!eq(Reflect.get(b, k), Reflect.get(c, k))) conflicts.push(k);
      changes[k] = Reflect.get(a, k);
    }
    return { changes, conflicts };
  };
  const base = diff(before, after, current),
    policy = diff(before.policy ?? {}, after.policy ?? {}, current.policy ?? {});
  const safe = (diff: typeof base) =>
    Object.fromEntries(Object.entries(diff.changes).filter(([k]) => !diff.conflicts.includes(k)));
  const partial = { ...current, ...safe(base), policy: { ...current.policy, ...safe(policy) } };
  return {
    partial,
    fields: [...Object.keys(base.changes), ...Object.keys(policy.changes)],
    conflicts: [...base.conflicts, ...policy.conflicts],
    result: { ...current, ...base.changes, policy: { ...current.policy, ...policy.changes } },
  };
}
export async function undo(id: string) {
  const row = (await journal()).find((e) => e.id === id);
  if (!row?.change || row.trash) throw Error(t("配置已改变，请重新预览"));
  const plan = await preview(row.change);
  check(!plan.conflict);
  await plan.apply();
  await journal((rows) =>
    rows.map((e) => (e.id === id ? { ...e, change: undefined, title: e.title + " · " + t("已恢复") } : e)),
  );
}
export async function preview(c: Change): Promise<Preview> {
  const missing = t("原对象不存在，请先恢复依赖项");
  if (c.kind === "ignore") {
    const current = JSON.stringify(readLocal<unknown>("discovery", {}));
    return {
      conflict: current !== c.after,
      detail: t("恢复此批次前的忽略列表和规则"),
      apply: async () => {
        check(current === JSON.stringify(readLocal("discovery", {})));
        check(writeLocal("discovery", JSON.parse(c.before)));
        window.dispatchEvent(new Event("discovery-restored"));
      },
    };
  }
  if (c.kind === "display") {
    const data = await api.modelDisplayGet();
    const same = (e: (typeof data.items)[number]) => e.model_id === c.id && e.client === c.client;
    const items = data.items.filter((e) => !same(e));
    if (c.before !== undefined) items.push({ model_id: c.id, client: c.client, shown: c.before });
    return {
      detail: c.client + " · " + (c.before === undefined ? t("默认") : c.before ? t("显示") : t("隐藏")),
      conflict: data.items.find(same)?.shown !== c.after,
      apply: async () => {
        const live = await api.modelDisplayGet();
        check(eq(live.items.find(same), data.items.find(same)));
        return api.modelDisplayUpdate({
          ...live,
          items: [...live.items.filter((e) => !same(e)), ...items.filter(same)],
        });
      },
    };
  }
  if (c.kind === "group") {
    const current = await api.routingGroupsGet(c.before.id!);
    const { fields, conflicts, result, partial } = groupChanges(c.before, c.after, current);
    return {
      detail: fields.map((key) => (conflicts.includes(key) ? key + " *" : key)).join(" · "),
      conflict: !!conflicts.length,
      apply: () => api.routingGroupsUpdate(current.id!, current.revision!, result),
      safeApply:
        conflicts.length && conflicts.length < fields.length
          ? () => api.routingGroupsUpdate(current.id!, current.revision!, partial)
          : undefined,
    };
  }
  if (c.kind === "deleted-group") {
    const slug = c.value.slug.slice(0, 36) + "-" + crypto.randomUUID().slice(0, 7);
    return {
      detail: t("将创建停用的新组，请核对成员") + " · group/" + slug,
      conflict: false,
      apply: () =>
        api.routingGroupsCreate({ ...c.value, id: undefined, revision: undefined, slug, enabled: false }),
    };
  }
  if (c.kind === "clients" && c.plugin) {
    const find = async () =>
      (await api.pluginsList()).items
        .find((p) => p.id === c.plugin)
        ?.providers.find((p) => p.id === c.provider)
        ?.models.find((m) => m.id === c.id);
    const model = await find();
    if (!model) throw Error(missing);
    return {
      detail: c.before?.join(", ") ?? t("默认"),
      conflict: !eq(model.configuredClients ?? model.visibleClients, c.after),
      apply: async () => {
        check(eq(await find(), model));
        return api.pluginsSetModelEnabled(c.plugin!, c.provider, {
          modelId: model.modelId,
          enabled: model.enabled,
          visibleClients: c.before ?? ["cursor", "codex", "claude_code", "claude_desktop"],
        });
      },
    };
  }
  const { items } = await api.providersList();
  if (c.kind === "deleted-provider") {
    if (items.some((p) => p.name === c.value.name || p.id === c.id)) throw Error(t("存在同名供应商"));
    return {
      detail: t("恢复为停用状态，请重新填写地址、密钥和请求头"),
      conflict: false,
      apply: async () => {
        check(!(await api.providersList()).items.some((p) => p.name === c.value.name || p.id === c.id));
        return api.providersCreate(c.value);
      },
    };
  }
  const p = items.find((p) => p.id === c.provider);
  if (!p) throw Error(missing);
  if (c.kind === "deleted-models") {
    const add = c.models.filter((m) => !p.models.some((old) => old.model_id === m.model_id));
    if (!add.length) throw Error(t("模型已存在"));
    return {
      detail: add.map((m) => m.model_id).join(", "),
      conflict: false,
      apply: async () => {
        const live = await api.providersList();
        const fresh = live.items.find((x) => x.id === p.id);
        if (!fresh) throw Error(missing);
        check(
          fresh.type === p.type &&
            fresh.base_url === p.base_url &&
            !add.some((m) => fresh.models.some((x) => x.model_id === m.model_id)),
        );
        return api.providersSyncModels(p.id, live.revision, {
          models: [...fresh.models.map((m) => ({ model_id: m.model_id, ...modelInput(m) })), ...add],
        });
      },
    };
  }
  const model = p.models.find((m) => m.id === c.id);
  if (!model) throw Error(missing);
  return {
    detail: c.before?.join(", ") ?? t("默认"),
    conflict: !eq(model.visible_clients, c.after),
    apply: async () => {
      const live = await api.providersList();
      const fresh = live.items.find((x) => x.id === p.id)?.models.find((x) => x.id === model.id);
      if (!fresh) throw Error(missing);
      check(eq(model.visible_clients, fresh.visible_clients));
      return api.providersUpdateModel(p.id, model.id, live.revision, {
        ...modelInput(fresh),
        visible_clients: c.before,
      });
    },
  };
}
