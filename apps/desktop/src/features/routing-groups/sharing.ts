import type { RouteRule, RoutingGroup, RouteStrategy } from "../../api/generated";
import type { ModelChoice } from "./catalog";
import { type UsedSlug, draftGroup, slugFor, strategyOptions } from "./routing";

// Portable group recipes only refer to models by public name and supplier label.
// Never serialize the member, account, runtime trace or destination objects.
export function recipe(group: RoutingGroup, options: ModelChoice[]) {
  const index = (id: string) => group.members.findIndex((m) => m.model_id === id);
  return JSON.stringify(
    {
      format: "crbyok/group/1",
      name: group.name,
      strategy: group.strategy,
      manual: index(group.manual_target ?? ""),
      affinity: group.policy?.affinity,
      models: group.members.map((m) => {
        const o = options.find((v) => v.value === m.model_id);
        return {
          model: o?.model ?? "",
          supplier: o?.group ?? "",
          weight: m.weight ?? 1,
          enabled: m.enabled,
          effort: m.options?.effort,
        };
      }),
      rules: group.policy?.rules?.map((r) => ({ ...r, targets: r.targets?.map(index) })),
    },
    null,
    2,
  );
}

export function duplicate(g: RoutingGroup, groups: UsedSlug[]): RoutingGroup {
  const name = t("{name} 副本", { name: g.name });
  return {
    ...g,
    id: undefined,
    revision: undefined,
    name,
    slug: slugFor(name, groups),
    enabled: false,
    policy: { ...g.policy, pinned: false, position: 0 },
    members: g.members.map((m) => ({ ...m, destination: "" })),
  };
}

export function readRecipe(text: string, options: ModelChoice[], groups: UsedSlug[]) {
  const data = JSON.parse(text);
  if (
    data?.format !== "crbyok/group/1" ||
    !Array.isArray(data.models) ||
    data.models.length > 512 ||
    typeof data.name !== "string"
  )
    throw Error(t("无法识别这份路由组配置"));
  const missing: string[] = [];
  const ids = new Set<string>();
  const group = draftGroup(data.name, groups);
  group.enabled = false;
  const mapped: (string | undefined)[] = data.models.map(
    (v: { model: string; supplier: string; weight: number; enabled: boolean; effort?: string }) => {
      const matches = options.filter((o) => o.model === v.model && o.group === v.supplier);
      if (matches.length !== 1 || ids.has(matches[0].value)) {
        missing.push(String(v.model || "?"));
        return undefined;
      }
      const id = matches[0].value;
      ids.add(id);
      group.members.push({
        model_id: id,
        enabled: v.enabled !== false,
        destination: "",
        weight: Math.min(100, Math.max(1, Math.floor(v.weight) || 1)),
        options: { effort: typeof v.effort === "string" ? v.effort : "" },
      });
      return id;
    },
  );
  group.strategy = strategyOptions().find((v) => v.value === data.strategy)?.value ?? "quota";
  group.manual_target = Number.isInteger(data.manual) ? mapped[data.manual] : null;
  const rules: RouteRule[] = [];
  for (const rule of data.rules ?? []) {
    const targets = rule.targets
      .filter(Number.isInteger)
      .map((i: number) => mapped[i])
      .filter(Boolean);
    if (targets.length)
      rules.push({
        targets,
        min_input: +rule.min_input || 0,
        max_input: +rule.max_input || 0,
        images: !!rule.images,
        entry: rule.entry ?? null,
        effort: String(rule.effort ?? ""),
        exclusive: !!rule.exclusive,
      });
  }
  group.policy = {
    rules,
    affinity: ["auto", "session", "off", "turn", "strict"].includes(data.affinity) ? data.affinity : "auto",
  };
  return { group, missing };
}

// Local suggestions never disclose model names or prompts to a remote service.
export function suggest(text: string, options: ModelChoice[], groups: UsedSlug[], base?: RoutingGroup) {
  const value = text.trim().toLowerCase();
  const modes: [RegExp, RouteStrategy][] = [
    [/轮流|轮询|rotat|rodízio/, "rotate"],
    [/权重|weight|peso/, "weighted"],
    [/顺序|备用|fallback|order|ordem/, "ordered"],
    [/速度|fast|rápido/, "fast"],
    [/额度|quota|cota/, "quota"],
    [/手动|manual/, "manual"],
  ];
  const strategy = modes.find(([re]) => re.test(value))?.[1] ?? base?.strategy ?? "quota";
  const matched = options.filter((o) =>
    [o.model, o.group, o.label].some((label) => !!label && value.includes(label.toLowerCase())),
  );
  const members = matched.length
    ? matched.map(
        (o) =>
          base?.members.find((m) => m.model_id === o.value) ?? {
            model_id: o.value,
            destination: "",
            enabled: true,
          },
      )
    : (base?.members ?? []);
  const g = base ?? draftGroup(text.slice(0, 40), groups);
  const keep = new Set(members.map((m) => m.model_id));
  const rules = g.policy?.rules?.filter((r) => r.targets?.every((id) => keep.has(id))) ?? [];
  return {
    ...g,
    members,
    strategy,
    policy: { ...g.policy, rules },
    manual_target: strategy === "manual" ? members[0]?.model_id : null,
  };
}
